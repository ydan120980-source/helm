import { useMemo, useState } from "react";
import {
  IconArrowRight,
  IconCopy,
  IconGitFork,
} from "@tabler/icons-react";
import {
  AgentAvatarStack,
  AgentConcentricSpinner,
  AgentHeatProgress,
  AgentMark,
  AgentShimmerText,
  AgentSignalBars,
  AgentStageTimeline,
  Button,
  Collapse,
  EmptyState,
  TreeChevron,
  type TaskAgentChip,
  type TaskPriorityTone,
  type TaskStageItem,
} from "@ui/kit";
import type { ActionBoardSnapshot, DerivedWorktreeSeat } from "@ui/data";
import type { TimelineSheetTarget } from "./timeline-sheet";

interface LaneDef {
  key: "working" | "needsYou" | "inReview" | "ready";
  dotTone: "work" | "err" | "warn" | "ok";
  title: string;
}

const LANES: LaneDef[] = [
  { key: "working", dotTone: "work", title: "进行中" },
  { key: "needsYou", dotTone: "err", title: "需要你介入" },
  { key: "inReview", dotTone: "warn", title: "审查中" },
  { key: "ready", dotTone: "ok", title: "可合并" },
];

function cardTone(seat: DerivedWorktreeSeat): "err" | "warn" | "ok" | "work" | "idle" {
  if (seat.status === "idle") return "idle";
  if (seat.status === "needs_you") return "err";
  if (seat.status === "in_review") return "warn";
  if (seat.status === "ready" || seat.status === "merged_cleanup") return "ok";
  return "work";
}

function priorityToneFor(seat: DerivedWorktreeSeat): TaskPriorityTone {
  if (seat.status === "needs_you") return "urgent";
  if (seat.status === "working") return "high";
  if (seat.status === "ready" || seat.status === "merged_cleanup") return "ok";
  return "normal";
}

function progressForSeat(seat: DerivedWorktreeSeat): number {
  if (seat.status === "ready" || seat.status === "merged_cleanup") return 100;
  if (seat.status === "in_review") return 78;
  if (seat.status === "needs_you") {
    if (seat.prNumber) return 62;
    return seat.dirtyCount > 0 ? 46 : 34;
  }
  if (seat.status === "working") {
    return seat.dirtyCount > 0 ? Math.min(68, 28 + Math.min(seat.dirtyCount, 10) * 4) : 18;
  }
  return 0;
}

function agentsForSeat(seat: DerivedWorktreeSeat): TaskAgentChip[] {
  const ids = seat.activeAgents?.length
    ? seat.activeAgents
    : seat.primaryAgent
      ? [seat.primaryAgent]
      : [];
  const unique = [...new Set(ids)];
  return unique.map(id => ({
    id,
    agent: id,
    label: id.charAt(0).toUpperCase() + id.slice(1),
  }));
}

function stagesForSeat(seat: DerivedWorktreeSeat): TaskStageItem[] {
  const leadAgent = seat.primaryAgent ?? seat.activeAgents?.[0] ?? undefined;
  const secondAgent = seat.activeAgents?.[1] ?? leadAgent;
  const isNeedsYou = seat.status === "needs_you";
  const isReview = seat.status === "in_review";
  const isReady = seat.status === "ready" || seat.status === "merged_cleanup";
  const isWorking = seat.status === "working";
  const retries = seat.governanceTripped ? 3 : seat.conflictCount > 0 || seat.governanceStatus === "fail" ? 2 : undefined;

  return [
    {
      id: "wt",
      label: `工作树 ${seat.branch ?? seat.worktreeName}`,
      status: "done",
      agent: leadAgent,
    },
    {
      id: "edit",
      label: seat.dirtyCount > 0 ? `已改动 ${seat.dirtyCount} 个文件` : "Agent 编写改动",
      liveText: seat.dirtyCount > 0 ? `持续修改中 · ${seat.dirtyCount} 处本地变更` : seat.statusLabel,
      status: isWorking ? "active" : "done",
      agent: leadAgent,
    },
    {
      id: "gate",
      label: isNeedsYou ? seat.statusLabel : "代码检查与冲突校验",
      liveText: isNeedsYou ? seat.statusLabel : "核对代码检查与边界规则…",
      status: isNeedsYou ? "fail" : isReview || isReady ? "done" : "pending",
      retries,
      branched: isNeedsYou,
      agent: secondAgent,
    },
    {
      id: "pr",
      label: seat.prNumber ? `PR #${seat.prNumber} 评审合并` : "准备提交与合并",
      liveText: seat.prNumber ? `PR #${seat.prNumber} 审查中…` : "等待审查通过…",
      status: isReady ? "done" : isReview ? "active" : "pending",
      branched: isNeedsYou,
      agent: leadAgent,
    },
  ];
}

export function ActionBoard({
  snapshot,
  loading,
  query,
  onOpenSeat,
  onOpenTimeline,
  onCopySeatHandoff,
}: {
  snapshot: ActionBoardSnapshot | null;
  loading: boolean;
  query: string;
  onOpenSeat: (seat: DerivedWorktreeSeat) => void;
  onOpenTimeline: (target: TimelineSheetTarget) => void;
  onCopySeatHandoff: (seat: DerivedWorktreeSeat) => void;
}) {
  const [showIdle, setShowIdle] = useState(false);
  const [expandedCards, setExpandedCards] = useState<Record<string, boolean>>({});
  const needle = query.trim().toLowerCase();

  const toggleExpand = (key: string) => {
    setExpandedCards(prev => ({ ...prev, [key]: !prev[key] }));
  };

  const matchSeat = (s: DerivedWorktreeSeat) =>
    !needle ||
    s.projectName.toLowerCase().includes(needle) ||
    (s.branch ?? "").toLowerCase().includes(needle) ||
    (s.taskTitle ?? "").toLowerCase().includes(needle) ||
    s.worktreeName.toLowerCase().includes(needle) ||
    s.statusLabel.toLowerCase().includes(needle) ||
    (s.prNumber ? String(s.prNumber).includes(needle) : false);

  const filteredLanes = useMemo(() => {
    const raw = snapshot?.lanes ?? { working: [], needsYou: [], inReview: [], ready: [] };
    if (!needle) return raw;
    return {
      working: raw.working.filter(matchSeat),
      needsYou: raw.needsYou.filter(matchSeat),
      inReview: raw.inReview.filter(matchSeat),
      ready: raw.ready.filter(matchSeat),
    };
  }, [snapshot, needle]);

  const idleSeats = useMemo(
    () => (snapshot?.idleSeats ?? []).filter(matchSeat),
    [snapshot, needle],
  );
  const idleCount = snapshot?.counts.idle ?? idleSeats.length;

  const totalVisible =
    filteredLanes.working.length +
    filteredLanes.needsYou.length +
    filteredLanes.inReview.length +
    filteredLanes.ready.length;

  if (loading && !snapshot) {
    return (
      <div className="pj-board-empty" data-action-board aria-busy="true">
        <EmptyState message="正在加载工作树与任务状态…" />
      </div>
    );
  }

  if (snapshot && totalVisible === 0 && !showIdle) {
    return (
      <div className="pj-board-empty flex-col gap-3" data-action-board>
        <EmptyState
          message={
            needle
              ? "没有匹配当前筛选条件的工作树任务。"
              : idleCount > 0
                ? `所有活跃工作区均干净空闲（已自动折叠 ${idleCount} 个无改动的主工作树），有未提交改动、待审 PR 或任务时会自动显示。`
                : "当前范围内暂无并行工作树活动，点击右上角「分配新工作树」即可开始。"
          }
          action={
            idleSeats.length > 0 ? (
              <Button variant="secondary" size="compact" onClick={() => setShowIdle(true)}>
                {`查看 ${idleSeats.length} 个空闲仓库`}
              </Button>
            ) : undefined
          }
        />
      </div>
    );
  }

  return (
    <div className="pj-board-wrap" role="region" aria-label="跨项目行动看板" data-action-board>
      <div className="pj-board">
        {LANES.map(lane => {
          const items = filteredLanes[lane.key];
          return (
            <section key={lane.key} className="pj-lane" aria-label={lane.title} data-board-lane={lane.key}>
              <div className="pj-lane-head">
                <div className="pj-lane-head-l">
                  {lane.dotTone === "work" && items.length > 0 ? (
                    <AgentConcentricSpinner size={13} tone="accent" />
                  ) : (
                    <span className="pj-seat-dot" data-tone={lane.dotTone} aria-hidden="true" />
                  )}
                  <span className="pj-lane-name">{lane.title}</span>
                </div>
                <span className="pj-lane-count tabular-nums">{items.length}</span>
              </div>

              <div className="pj-lane-cards">
                {items.map(seat => {
                  const cardKey = `${seat.projectId}:${seat.worktreeId}`;
                  const panelId = `board-seat-panel-${seat.projectId}-${seat.worktreeId}`;
                  const tone = cardTone(seat);
                  const title = seat.taskTitle || seat.branch || seat.worktreeName;
                  const costText = seat.estimatedCostUsd > 0 ? `$${seat.estimatedCostUsd.toFixed(2)}` : "";
                  const progress = progressForSeat(seat);
                  const seatAgents = agentsForSeat(seat);
                  const expanded = Boolean(expandedCards[cardKey]);
                  const isWorking = seat.status === "working" || seat.status === "in_review";

                  return (
                    <article
                      key={cardKey}
                      className="pj-board-card"
                      data-board-card={cardKey}
                      data-expanded={expanded ? "true" : undefined}
                      tabIndex={0}
                      aria-label={`打开 ${seat.projectName} · ${title}（${seat.statusLabel}）`}
                      onClick={() => onOpenSeat(seat)}
                      onKeyDown={e => {
                        if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
                          e.preventDefault();
                          onOpenSeat(seat);
                        }
                      }}
                    >
                      {/* Row 1: Full-width Emblem + Title + single clean expand chevron (no progress squeeze) */}
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex min-w-0 flex-1 items-center gap-2">
                          <span className="ff-agent-emblem ff-agent-emblem-sm" data-phase={tone === "err" ? "fail" : tone === "ok" ? "done" : "running"}>
                            {seat.primaryAgent ? (
                              <AgentMark agent={seat.primaryAgent} variant="icon" size={14} />
                            ) : (
                              <IconGitFork size={14} aria-hidden="true" />
                            )}
                          </span>
                          <h3 className="pj-board-card-title min-w-0 flex-1" title={title}>{title}</h3>
                        </div>
                        <div className="flex shrink-0 items-center" onClick={e => e.stopPropagation()}>
                          <button
                            type="button"
                            className="ff-agent-more-btn"
                            aria-expanded={expanded}
                            aria-controls={panelId}
                            aria-label={expanded ? "收起执行轨迹" : "展开执行轨迹"}
                            title={expanded ? "收起执行轨迹" : "展开执行轨迹"}
                            onClick={() => toggleExpand(cardKey)}
                          >
                            <TreeChevron open={expanded} />
                          </button>
                        </div>
                      </div>

                      {/* Row 2: Location / PR / Cost on left + Heat Progress Bar on right (single source of truth) */}
                      <div className="flex items-center justify-between gap-2">
                        <div className="pj-board-card-loc min-w-0 flex-1">
                          <span className="pj-board-card-branch" title={`${seat.projectName} / ${seat.branch ?? seat.worktreeName}`}>
                            {`${seat.projectName} / ${seat.branch ?? seat.worktreeName}`}
                          </span>
                          {seat.prNumber ? <span className="shrink-0 tabular-nums">{`#${seat.prNumber}`}</span> : null}
                          {costText ? <span className="shrink-0 tabular-nums">{costText}</span> : null}
                        </div>
                        <AgentHeatProgress percent={progress} width={52} aria-label={`${title} 进度`} />
                      </div>

                      {/* Collapsible Direct Inline Timeline — zero nested card-in-card or duplicate header */}
                      <div onClick={e => e.stopPropagation()}>
                        <Collapse open={expanded} id={panelId} aria-label={`${title} 执行轨迹`}>
                          <div className="flex flex-col gap-2.5 border-t border-border/45 pt-2.5 pb-1">
                            <AgentStageTimeline
                              stages={stagesForSeat(seat)}
                              phase={tone === "err" ? "fail" : tone === "ok" ? "done" : "running"}
                            />
                            {seatAgents.length > 0 ? (
                              <div className="ff-agent-chip-row pt-0.5">
                                {seatAgents.map(chip => (
                                  <span key={chip.id} className="ff-agent-chip">
                                    {chip.agent ? <AgentMark agent={chip.agent} variant="icon" size={14} /> : null}
                                    <span>{chip.label || chip.agent || chip.id}</span>
                                  </span>
                                ))}
                              </div>
                            ) : null}
                          </div>
                        </Collapse>
                      </div>

                      {/* Row 2: Priority Signal + Active Spinner/Shimmer + Overlapping Avatar Stack & Quick Actions */}
                      <div className="pj-board-card-foot">
                        <span className="pj-board-card-st min-w-0" data-tone={tone}>
                          {isWorking ? (
                            <AgentConcentricSpinner size={13} tone={tone === "warn" ? "warn" : "accent"} />
                          ) : (
                            <AgentSignalBars tone={priorityToneFor(seat)} />
                          )}
                          <AgentShimmerText
                            text={seat.statusLabel}
                            active={seat.status === "working"}
                            className="truncate"
                          />
                        </span>
                        <div className="flex shrink-0 items-center gap-2" onClick={e => e.stopPropagation()}>
                          {!expanded && seatAgents.length > 0 ? (
                            <AgentAvatarStack items={seatAgents} size={20} max={3} />
                          ) : null}
                          <div className="pj-board-card-quick">
                            <button
                              type="button"
                              className="pj-inline-link pj-inline-link-muted"
                              onClick={() =>
                                onOpenTimeline({
                                  projectId: seat.projectId,
                                  projectName: seat.projectName,
                                  title,
                                  worktreeId: seat.worktreeId,
                                  branch: seat.branch,
                                  prNumber: seat.prNumber,
                                  prUrl: seat.prUrl,
                                  primaryAgent: seat.primaryAgent,
                                })
                              }
                            >
                              <span>{"时间线"}</span>
                              <IconArrowRight size={12} aria-hidden="true" />
                            </button>
                            <button
                              type="button"
                              className="pj-inline-link"
                              onClick={() => onCopySeatHandoff(seat)}
                            >
                              <IconCopy size={12} aria-hidden="true" />
                              <span>{"交给 Agent"}</span>
                            </button>
                          </div>
                        </div>
                      </div>
                    </article>
                  );
                })}
                {items.length === 0 ? (
                  <div className="pj-lane-empty">{"暂无条目"}</div>
                ) : null}
              </div>
            </section>
          );
        })}
      </div>
      {idleSeats.length > 0 ? (
        <div className="pj-board-idle-bar" data-board-idle-bar>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-micro text-muted-foreground tabular-nums">
              {`已自动折叠 ${idleSeats.length} 个干净空闲的 Git 仓库主工作树`}
            </span>
            <Button variant="ghost" size="compact" onClick={() => setShowIdle(v => !v)}>
              {showIdle ? "收起空闲仓库" : "展开查看"}
            </Button>
          </div>
          {showIdle ? (
            <div className="mt-2 flex flex-wrap gap-2">
              {idleSeats.map(seat => (
                <button
                  key={`${seat.projectId}:${seat.worktreeId}`}
                  type="button"
                  onClick={() => onOpenSeat(seat)}
                  className="pj-board-idle-chip"
                >
                  <IconGitFork size={13} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                  <span className="truncate font-medium">{seat.projectName}</span>
                  {seat.branch ? <span className="shrink-0 text-micro text-muted-foreground">{seat.branch}</span> : null}
                </button>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
