import { useMemo, useState } from "react";
import {
  IconAlertCircle,
  IconArrowRight,
  IconCircleCheck,
  IconClock,
  IconCopy,
  IconGitFork,
  IconLoader2,
} from "@tabler/icons-react";
import { AgentMark, Button, EmptyState } from "@ui/kit";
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

function CardStatusIcon({ tone }: { tone: "err" | "warn" | "ok" | "work" | "idle" }) {
  if (tone === "err") return <IconAlertCircle size={13} aria-hidden="true" />;
  if (tone === "ok" || tone === "idle") return <IconCircleCheck size={13} aria-hidden="true" />;
  if (tone === "warn") return <IconClock size={13} aria-hidden="true" />;
  return <IconLoader2 size={13} aria-hidden="true" />;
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
  const needle = query.trim().toLowerCase();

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
                <span className="pj-seat-dot" data-tone={lane.dotTone} aria-hidden="true" />
                <span className="pj-lane-name">{lane.title}</span>
              </div>
              <span className="pj-lane-count">{items.length}</span>
            </div>

            <div className="pj-lane-cards">
              {items.map(seat => {
                const cardKey = `${seat.projectId}:${seat.worktreeId}`;
                const tone = cardTone(seat);
                const title = seat.taskTitle || seat.branch || seat.worktreeName;
                const costText = seat.estimatedCostUsd > 0 ? `$${seat.estimatedCostUsd.toFixed(2)}` : "";

                return (
                  <article
                    key={cardKey}
                    className="pj-board-card"
                    data-board-card={cardKey}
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
                    <div className="pj-board-card-top">
                      <span className="pj-board-card-mark">
                        {seat.primaryAgent ? (
                          <AgentMark agent={seat.primaryAgent} variant="icon" size={16} />
                        ) : (
                          <IconGitFork size={15} className="text-muted-foreground" aria-hidden="true" />
                        )}
                      </span>
                      <h3 className="pj-board-card-title" title={title}>{title}</h3>
                    </div>

                    <div className="pj-board-card-loc">
                      <span className="pj-board-card-branch" title={`${seat.projectName} / ${seat.branch ?? seat.worktreeName}`}>
                        {`${seat.projectName} / ${seat.branch ?? seat.worktreeName}`}
                      </span>
                      {seat.prNumber ? <span className="shrink-0">{`#${seat.prNumber}`}</span> : null}
                      {costText ? <span className="pj-board-card-meta-r">{costText}</span> : null}
                    </div>

                    <div className="pj-board-card-foot">
                      <span className="pj-board-card-st" data-tone={tone}>
                        <CardStatusIcon tone={tone} />
                        <span>{seat.statusLabel}</span>
                      </span>
                      <div
                        className="pj-board-card-quick"
                        onClick={e => e.stopPropagation()}
                      >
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
                  {seat.branch ? <span className="shrink-0 font-mono text-micro text-muted-foreground">{seat.branch}</span> : null}
                </button>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
