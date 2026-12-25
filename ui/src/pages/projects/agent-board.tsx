import { useMemo, useState } from "react";
import {
  IconArrowRight,
  IconBook,
  IconPlugConnected,
  IconRefresh,
  IconSparkles,
} from "@tabler/icons-react";
import {
  AgentAvatarStack,
  AgentMark,
  Button,
  Disclosure,
  EmptyState,
  HairlineRow,
  IconButton,
  InlineConfirmAction,
  Segmented,
  toast,
  type TaskAgentChip,
} from "@ui/kit";
import {
  getProjectBridge,
  type ActionBoardSnapshot,
  type DerivedWorktreeSeat,
  type MeshSnapshot,
  type ProjectEntry,
  type ReviewSession,
  type WorkspaceItem,
} from "@ui/data";
import { ActionBoard } from "./action-board";
import { formatRunWhen } from "./governance-panels";
import { AgentSurfaceSlot, filterWorkspaceItems } from "./agent-surface-slot";
import { isCancellableReview } from "./agent-review-section";
import type { TimelineSheetTarget } from "./timeline-sheet";

type BoardLens = "collab" | "worktrees";
type ItemFilter = "all" | "decision" | "plan_todo" | "finding" | "consensus";

export function AgentBoard({
  project,
  projects,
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
  onOpenTimeline,
  onCopySeatHandoff,
  onNavigateGovernance,
  onNavigateStorage,
  onNavigatePage,
  onRunGovernanceTier,
  onOpenFile,
}: {
  project: ProjectEntry | null;
  projects: ProjectEntry[];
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
  onOpenTimeline: (target: TimelineSheetTarget) => void;
  onCopySeatHandoff: (seat: DerivedWorktreeSeat) => void;
  onNavigateGovernance: () => void;
  onNavigateStorage: () => void;
  onNavigatePage?: (page: string) => void;
  onRunGovernanceTier?: (tier: "quick" | "pre_commit" | "full") => void;
  onOpenFile?: (projectId: string, worktreeId: string | null, appId: string, relPath: string, line?: number | null) => void;
}) {
  const bridge = getProjectBridge();
  const [lens, setLens] = useState<BoardLens>("collab");
  const [itemFilter, setItemFilter] = useState<ItemFilter>("all");
  const [showClosed, setShowClosed] = useState(false);
  const [cancellingId, setCancellingId] = useState<string | null>(null);

  const activeProject = project ?? projects[0] ?? null;
  const agents = meshSnapshot?.agents ?? [];
  const connectedAgents = useMemo(() => agents.filter(a => a.mcpConnected), [agents]);
  const connectedChips: TaskAgentChip[] = useMemo(
    () => connectedAgents.map(a => ({ id: a.agent, agent: a.agent, label: a.label })),
    [connectedAgents],
  );

  const needle = query.trim().toLowerCase();
  const workspaceItems: WorkspaceItem[] = useMemo(() => {
    const raw = meshSnapshot?.workspaceItems ?? [];
    if (!needle) return raw;
    return raw.filter(it =>
      it.title.toLowerCase().includes(needle) ||
      (it.summary ?? "").toLowerCase().includes(needle) ||
      (it.projectName ?? "").toLowerCase().includes(needle) ||
      it.sourceAgent.toLowerCase().includes(needle) ||
      it.tags.some(t => t.toLowerCase().includes(needle)),
    );
  }, [meshSnapshot?.workspaceItems, needle]);

  const boardItems = useMemo(
    () =>
      workspaceItems.filter(it => {
        if (project && it.projectId !== project.id) return false;
        const onBoard =
          it.targetPage === "projects.board" ||
          (it.targetPage !== "projects.governance" && it.targetPage !== "projects.storage");
        return onBoard;
      }),
    [workspaceItems, project],
  );

  const pendingDecisionCount = useMemo(
    () => boardItems.filter(i => i.kind === "decision" && i.status === "pending_human").length,
    [boardItems],
  );

  const openBoardCount = useMemo(
    () =>
      boardItems.filter(
        i =>
          i.status !== "resolved" &&
          i.status !== "completed" &&
          i.status !== "cancelled" &&
          i.status !== "archived" &&
          i.status !== "rejected",
      ).length,
    [boardItems],
  );

  const activeReviews: ReviewSession[] = useMemo(() => {
    return (meshSnapshot?.sessions ?? []).filter(s => {
      if (project && s.projectId !== project.id) return false;
      return isCancellableReview(s.status);
    });
  }, [meshSnapshot?.sessions, project]);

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

  const worktreeActiveCount =
    (boardSnapshot?.counts.working ?? 0) +
    (boardSnapshot?.counts.needsYou ?? 0) +
    (boardSnapshot?.counts.inReview ?? 0) +
    (boardSnapshot?.counts.ready ?? 0);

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

  return (
    <div className="pj-mesh-canvas" data-agent-board>
      <div className="pj-mesh-inner">
        {/* Quiet single-line connection status bar */}
        <section className="pj-mesh-pulse" aria-label="Agent 连接状态">
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1.5">
            <div className="flex items-center gap-2">
              <span
                className="pj-status-dot"
                data-tone={connectedAgents.length > 0 ? "ok" : "warn"}
                aria-hidden="true"
              />
              <span className="text-caption font-semibold text-foreground">
                {connectedAgents.length > 0 ? `已连接 ${connectedAgents.length} 个 Agent` : "尚未连接外部 Agent"}
              </span>
            </div>

            {connectedChips.length > 0 ? (
              <button
                type="button"
                className="kit-avatar-trigger"
                onClick={onOpenConnect}
                aria-label="管理 Agent 连接"
                title="管理 Agent 连接"
              >
                <AgentAvatarStack items={connectedChips} size={20} max={5} />
              </button>
            ) : null}

            {activeProject ? (
              <span className="text-micro text-muted-foreground">
                {project ? `当前范围：${project.name}` : "全部项目"}
              </span>
            ) : null}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            <Button
              variant={connectedAgents.length === 0 ? "primary" : "secondary"}
              size="compact"
              leadingIcon={IconPlugConnected}
              onClick={onOpenConnect}
            >
              {connectedAgents.length === 0 ? "连接 Agent" : `连接 (${connectedAgents.length}/${agents.length || 6})`}
            </Button>
            <Button
              variant="ghost"
              size="compact"
              leadingIcon={IconBook}
              onClick={onOpenLibrary}
            >
              {"规范与风格"}
            </Button>
            <IconButton
              icon={IconRefresh}
              size="compact"
              label="刷新协同状态"
              disabled={meshLoading}
              onClick={() => void onRefreshMesh()}
            />
          </div>
        </section>

        {/* Main Panel: Global Agent Collaboration Hub | Parallel Worktrees */}
        <section className="pj-gov-panel" aria-label="全局协同看板">
          <div className="pj-gov-panel-bar">
            <Segmented
              size="compact"
              value={lens}
              onChange={v => setLens(v as BoardLens)}
              aria-label="切换看板视图"
              items={[
                {
                  value: "collab",
                  label: "协同动态",
                  count: pendingDecisionCount > 0 ? `${pendingDecisionCount} 待拍板` : openBoardCount > 0 ? String(openBoardCount) : undefined,
                  countTone: pendingDecisionCount > 0 ? "danger" : undefined,
                },
                {
                  value: "worktrees",
                  label: "并行工作树",
                  count: worktreeActiveCount > 0 ? String(worktreeActiveCount) : undefined,
                },
              ]}
            />

            {lens === "collab" ? (
              <div className="flex flex-wrap items-center gap-2">
                <Segmented
                  size="compact"
                  value={itemFilter}
                  onChange={v => setItemFilter(v as ItemFilter)}
                  aria-label="按内容类型筛选"
                  items={[
                    { value: "all", label: "全部" },
                    { value: "decision", label: "待拍板", count: pendingDecisionCount > 0 ? String(pendingDecisionCount) : undefined },
                    { value: "plan_todo", label: "计划与待办" },
                    { value: "finding", label: "新发现" },
                    { value: "consensus", label: "共识风格" },
                  ]}
                />
                <Button
                  variant="ghost"
                  size="compact"
                  onClick={() => setShowClosed(v => !v)}
                >
                  {showClosed ? "隐藏已完结" : "查看已完结"}
                </Button>
              </div>
            ) : null}
          </div>

          <div className="pj-gov-ruler" aria-hidden="true" />

          <div className="pj-gov-list-body">
            {lens === "worktrees" ? (
              <ActionBoard
                snapshot={boardSnapshot}
                loading={boardLoading}
                query={query}
                onOpenSeat={onOpenSeat}
                onOpenTimeline={onOpenTimeline}
                onCopySeatHandoff={onCopySeatHandoff}
              />
            ) : (
              <div className="flex flex-col gap-5">
                {/* Quiet cross-link strip only when active reviews exist; review launching lives in Code Checks */}
                {activeReviews.length > 0 ? (
                  <div className="flex flex-col border-b border-border pb-2" data-board-active-reviews>
                    {activeReviews.slice(0, 3).map(sess => (
                      <HairlineRow
                        key={sess.sessionId}
                        leading={<IconSparkles size={14} aria-hidden="true" />}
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
                                    : sess.status === "awaiting_fix" || sess.status === "awaiting_reverify"
                                      ? "warn"
                                      : "neutral"
                              }
                            >
                              {sess.status === "escalated"
                                ? "需你决定"
                                : sess.status === "waiting_for_agent" || sess.status === "open"
                                  ? "待 Agent 接单"
                                  : sess.status === "awaiting_fix"
                                    ? "待修复"
                                    : sess.status === "awaiting_reverify"
                                      ? "待复验"
                                      : "审查中"}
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
                              onClick={onNavigateGovernance}
                            >
                              {"去代码检查查看"}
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
                ) : null}

                {/* Core global Agent surface: Decisions, Plans, Todos, Findings, Consensus, Custom Blocks */}
                {visibleBoardItems.length > 0 ? (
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
                  />
                ) : boardItems.length > 0 ? (
                  <EmptyState
                    message={
                      itemFilter !== "all"
                        ? "当前筛选下没有内容。"
                        : "所有事项都已完结。"
                    }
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
                ) : (
                  <EmptyState
                    message={
                      connectedAgents.length === 0
                        ? "连接本机 AI 工具后，工作中的新发现、计划、待拍板决定与共识风格会直接汇总到这里。"
                        : "当前没有待处理事项。外部 Agent 同步过来的计划、待决问题、共识风格与自定义模块会实时显示在这里。"
                    }
                    action={
                      connectedAgents.length === 0 ? (
                        <Button
                          variant="primary"
                          size="compact"
                          leadingIcon={IconPlugConnected}
                          onClick={onOpenConnect}
                        >
                          {"连接一个 Agent"}
                        </Button>
                      ) : (
                        <div className="flex flex-wrap items-center gap-2">
                          <Button variant="secondary" size="compact" onClick={onNavigateGovernance}>
                            {"去代码检查"}
                          </Button>
                          <Button variant="ghost" size="compact" onClick={onOpenStylePanel}>
                            {"界面风格"}
                          </Button>
                        </div>
                      )
                    }
                  />
                )}

                {activities.length > 0 ? (
                  <div className="pt-2">
                    <Disclosure flush summary={`最近同步记录 (${activities.length})`}>
                      <div className="flex flex-col pt-1">
                        {activities.slice(0, 8).map(act => (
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
                    </Disclosure>
                  </div>
                ) : null}
              </div>
            )}
          </div>
        </section>
      </div>
    </div>
  );
}
