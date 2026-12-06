import { useEffect, useMemo, useState } from "react";
import { IconMessages } from "@tabler/icons-react";
import { AgentMark, Badge, Button, EmptyState, Marquee, Select, SideRow, SplitPane } from "@ui/kit";
import { getGlobals, normalizePathKey, useSessionsHost, type GitState, type ProjectEntry, type ProjectGovernanceState, type SessionRow } from "@ui/data";
import { useInsightsHost } from "@ui/data/insights-host";
import { Projects } from "../cost/projects";
import { GovernanceBudgetGuardBar } from "./governance-panels";

const OPAQUE_ID = /^(?:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|[0-9a-f]{24,}|ses_[A-Za-z0-9_-]{12,})$/i;
function compactTokens(value: number) {
  if (!Number.isFinite(value) || value <= 0) return "0";
  if (value >= 1e9) return (value / 1e9).toFixed(2) + "B";
  if (value >= 1e6) return (value / 1e6).toFixed(1) + "M";
  if (value >= 1e3) return (value / 1e3).toFixed(1) + "K";
  return String(Math.round(value));
}

export function SessionsBudgetTab({
  project,
  git,
  governance = null,
  worktreeId = null,
  onGovernanceStateChange,
  onOpenGovernance,
  active = true,
}: {
  project: ProjectEntry | null;
  git: GitState | null;
  governance?: ProjectGovernanceState | null;
  worktreeId?: string | null;
  onGovernanceStateChange?: (next: ProjectGovernanceState) => void;
  onOpenGovernance?: () => void;
  active?: boolean;
}) {
  const sessionsHost = useSessionsHost(active);
  const insights = useInsightsHost(active);
  const catalog = getGlobals().agentCatalog.agents;
  const [wtFilter, setWtFilter] = useState<string>("all");

  useEffect(() => {
    if (!active) return;
    void sessionsHost.ensure("all");
  }, [active, sessionsHost]);

  useEffect(() => {
    setWtFilter("all");
  }, [project?.id]);

  const rawSessions = (sessionsHost.get().all ?? sessionsHost.get().list)?.sessions ?? [];
  const projectSessions = useMemo(() => {
    if (!project) return [];
    const roots = [project.root, ...project.worktreePaths, ...(project.aliasPaths ?? [])]
      .map(normalizePathKey)
      .filter(Boolean);
    return (rawSessions as SessionRow[])
      .filter(s => {
        const key = normalizePathKey(s.cwd);
        return Boolean(key) && roots.some(r => key === r || key.startsWith(r + "/"));
      })
      .sort((a, b) => b.end.localeCompare(a.end));
  }, [rawSessions, project]);

  const worktreeNameByPath = useMemo(() => {
    const list = (git?.worktrees ?? []).map(wt => ({
      id: wt.id,
      key: normalizePathKey(wt.path),
      label: wt.branch ? `${wt.name} · ${wt.branch}` : wt.name,
    }));
    return (cwd: string | null) => {
      const ck = normalizePathKey(cwd);
      if (!ck) return null;
      return list.find(w => ck === w.key || ck.startsWith(w.key + "/")) ?? null;
    };
  }, [git]);

  const sessionByKey = useMemo(() => new Map((rawSessions as SessionRow[]).map(s => [s.key, s])), [rawSessions]);
  const filteredSessions = useMemo(() => {
    if (wtFilter === "all") return projectSessions;
    return projectSessions.filter(s => worktreeNameByPath(s.cwd)?.id === wtFilter);
  }, [projectSessions, wtFilter, worktreeNameByPath]);

  const openSession = (session: SessionRow) => {
    sessionsHost.read(session);
    window.appShell?.navigate("sessions");
  };

  const budgetPane = (
    <div className="pj-pane bg-surface-1">
      <div className="pj-pane-scroll pj-budget-pane p-4">
        <Projects />
      </div>
    </div>
  );

  if (!project) {
    return (
      <div className="pj-subpage" data-project-sessions-budget="all">
        {budgetPane}
      </div>
    );
  }

  const hasMultipleWorktrees = Boolean(git?.worktrees && git.worktrees.length > 1);

  return (
    <div className="pj-subpage" data-project-sessions-budget={project.id}>
      <SplitPane
        direction="horizontal"
        initialSize={0.52}
        minFirst={300}
        minSecond={320}
        collapseAt={680}
        storageKey="qd.projects.sessions.v1"
        ariaLabel="调整项目会话与预算分栏宽度"
        first={
          <div className="pj-pane">
            <div className="pj-subbar">
              <div className="flex min-w-0 items-center gap-2">
                <span className="truncate text-caption font-semibold text-foreground">
                  {"关联 Agent 会话"}
                </span>
                <span className="text-micro text-muted-foreground tabular-nums">
                  {filteredSessions.length + " 条记录"}
                </span>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                {hasMultipleWorktrees && git ? (
                  <Select
                    size="compact"
                    aria-label="按 Worktree 筛选会话"
                    value={wtFilter}
                    onChange={setWtFilter}
                    options={[
                      { value: "all", label: `全部 Worktree (${projectSessions.length})` },
                      ...git.worktrees.map(wt => ({
                        value: wt.id,
                        label: wt.branch ? `${wt.name} (${wt.branch})` : wt.name,
                      })),
                    ]}
                  />
                ) : null}
                <Button
                  variant="secondary"
                  size="compact"
                  leadingIcon={IconMessages}
                  onClick={() => {
                    sessionsHost.drillDown("all", "all", project.name);
                    window.appShell?.navigate("sessions");
                  }}
                >
                  {"在会话页筛选此项目"}
                </Button>
              </div>
            </div>

            <GovernanceBudgetGuardBar
              project={project}
              worktreeId={worktreeId}
              state={governance}
              sessions={filteredSessions}
              scopeLabel={
                wtFilter === "all"
                  ? undefined
                  : (git?.worktrees.find(w => w.id === wtFilter)?.name ?? "当前筛选 Worktree")
              }
              onStateChange={onGovernanceStateChange}
              onOpenGovernance={onOpenGovernance}
            />

            <div className="pj-pane-scroll p-2" data-project-session-list>
              {filteredSessions.length ? (
                <div className="flex flex-col gap-0.5">
                  {filteredSessions.slice(0, 60).map(session => {
                    const tokens = session.days.reduce((sum, d) => sum + d.totalTokens, 0);
                    const pricedDays = session.days.filter(d => d.estimatedCostUsd !== null);
                    const cost = pricedDays.length
                      ? pricedDays.reduce((sum, d) => sum + (d.estimatedCostUsd ?? 0), 0)
                      : null;
                    const wtMatch = worktreeNameByPath(session.cwd);
                    const agentName = catalog[session.agent]?.name ?? insights.format.agent(session.agent);
                    const rawFallback = session.id && !OPAQUE_ID.test(session.id)
                      ? session.id
                      : `${agentName} 会话 · ${session.end.slice(5, 16).replace("T", " ")}`;
                    const label = sessionsHost.labels()[session.key]?.alias || session.title || session.subagentRole || rawFallback;
                    const isSub = Boolean(session.isSubagent || session.parentKey || session.parentId);
                    const parentRow = session.parentKey ? sessionByKey.get(session.parentKey) ?? null : null;
                    const parentName = parentRow
                      ? (sessionsHost.labels()[parentRow.key]?.alias || parentRow.title || parentRow.project || "父会话")
                      : (session.parentId ? session.parentId.slice(0, 8) + "…" : null);

                    return (
                      <SideRow
                        key={session.key}
                        onClick={() => openSession(session)}
                        lead={<AgentMark agent={session.agent} variant="icon" size={16} />}
                        tail={
                          <span className="flex shrink-0 items-center gap-2 pl-2 text-caption tabular-nums">
                            <span className="text-muted-foreground" title={insights.format.count(tokens) + " Token"}>{compactTokens(tokens)}</span>
                            <span className="font-medium text-foreground">{cost !== null ? "$" + cost.toFixed(2) : "未定价"}</span>
                          </span>
                        }
                        below={
                          <span className="flex min-w-0 items-center gap-1.5 text-micro text-muted-foreground">
                            <span className="shrink-0">{agentName}</span>
                            {isSub && parentName ? (
                              <>
                                <span aria-hidden="true">·</span>
                                <span className="truncate">{"由「" + parentName + "」拉取"}</span>
                              </>
                            ) : null}
                            {hasMultipleWorktrees && wtMatch ? (
                              <>
                                <span aria-hidden="true">·</span>
                                <span className="truncate font-mono">{wtMatch.label}</span>
                              </>
                            ) : null}
                            {session.models[0] ? (
                              <>
                                <span aria-hidden="true">·</span>
                                <span className="truncate">{session.models[0]}</span>
                              </>
                            ) : null}
                            <span aria-hidden="true">·</span>
                            <span className="shrink-0 tabular-nums">{session.end.slice(0, 16).replace("T", " ")}</span>
                          </span>
                        }
                        title={session.cwd || label}
                      >
                        <span className="flex min-w-0 items-center gap-1.5">
                          {isSub ? <Badge tone="neutral">{"子 Agent"}</Badge> : null}
                          <Marquee text={label} className="min-w-0 flex-1 font-medium" />
                        </span>
                      </SideRow>
                    );
                  })}
                </div>
              ) : (
                <EmptyState message="暂未检测到关联到此项目或 Worktree 目录的会话记录。" />
              )}
            </div>
          </div>
        }
        second={budgetPane}
      />
    </div>
  );
}
