import { useEffect, useMemo, useState } from "react";
import { IconMessages } from "@tabler/icons-react";
import { AgentMark, Badge, Button, EmptyState, Marquee, Segmented, Select, SideRow, SplitPane } from "@ui/kit";
import { getGlobals, normalizePathKey, useSessionsHost, type GitState, type ProjectEntry, type ProjectGovernanceState, type ProjectOverview, type SessionRow } from "@ui/data";
import { useInsightsHost } from "@ui/data/insights-host";
import { Projects } from "../cost/projects";
import { GovernanceBudgetGuardBar } from "./governance-panels";
import { buildSessionCleanHandoff, type ProjectHandoffContext } from "./agent-handoff";
import { AgentHandoffIconButton } from "./agent-handoff-ui";
import { PageAgentSurface } from "./page-agent-surface";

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
  overview = null,
  governance = null,
  worktreeId = null,
  onGovernanceStateChange,
  onOpenGovernance,
  active = true,
}: {
  project: ProjectEntry | null;
  git: GitState | null;
  overview?: ProjectOverview | null;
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
  const [groupMode, setGroupMode] = useState<"flat" | "worktree">("flat");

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
      .sort((a, b) => (b.end > a.end ? 1 : b.end < a.end ? -1 : 0));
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

  const groupedByWorktree = useMemo(() => {
    if (groupMode !== "worktree") return [];
    const groups = new Map<string, {
      id: string;
      label: string;
      sessions: SessionRow[];
      tokens: number;
      cost: number;
      hasPriced: boolean;
    }>();
    for (const s of filteredSessions) {
      const m = worktreeNameByPath(s.cwd);
      const id = m?.id ?? "__other__";
      const label = m?.label ?? project?.name ?? "主目录";
      const cur = groups.get(id) ?? { id, label, sessions: [], tokens: 0, cost: 0, hasPriced: false };
      cur.sessions.push(s);
      for (const d of s.days) {
        cur.tokens += d.totalTokens;
        if (d.estimatedCostUsd !== null) {
          cur.cost += d.estimatedCostUsd;
          cur.hasPriced = true;
        }
      }
      groups.set(id, cur);
    }
    return [...groups.values()].sort((a, b) => b.cost - a.cost || b.tokens - a.tokens);
  }, [groupMode, filteredSessions, worktreeNameByPath, project?.name]);

  const handoffCtx: ProjectHandoffContext | null = useMemo(
    () => (project ? { project, git, overview, governance } : null),
    [project, git, overview, governance],
  );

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
                <Segmented
                  size="compact"
                  value={groupMode}
                  onChange={v => setGroupMode(v as "flat" | "worktree")}
                  aria-label="会话展示方式"
                  items={[
                    { value: "flat", label: "全部" },
                    { value: "worktree", label: "按工作树分组" },
                  ]}
                />
                {hasMultipleWorktrees && git ? (
                  <Select
                    size="compact"
                    aria-label="按工作树筛选会话"
                    value={wtFilter}
                    onChange={setWtFilter}
                    options={[
                      { value: "all", label: `全部工作树 (${projectSessions.length})` },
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
              git={git}
              overview={overview}
              worktreeId={worktreeId}
              state={governance}
              sessions={filteredSessions}
              scopeLabel={
                wtFilter === "all"
                  ? undefined
                  : (git?.worktrees.find(w => w.id === wtFilter)?.name ?? "当前工作树")
              }
              onStateChange={onGovernanceStateChange}
              onOpenGovernance={onOpenGovernance}
            />

            <div className="pj-pane-scroll p-2" data-project-session-list>
              {filteredSessions.length ? (
                groupMode === "worktree" ? (
                  <div className="flex flex-col gap-3" data-sessions-grouped-worktree>
                    {groupedByWorktree.map(group => (
                      <div key={group.id} className="flex flex-col gap-1">
                        <div className="flex items-center justify-between gap-2 rounded-lg bg-surface-1 px-2.5 py-1.5 text-micro">
                          <span className="truncate font-semibold text-foreground">{group.label}</span>
                          <span className="flex shrink-0 items-center gap-2 text-muted-foreground tabular-nums">
                            <span>{`${group.sessions.length} 会话`}</span>
                            <span>{compactTokens(group.tokens)}</span>
                            <span className="font-medium text-foreground">
                              {group.hasPriced ? `$${group.cost.toFixed(2)}` : "未定价"}
                            </span>
                          </span>
                        </div>
                        {group.sessions.slice(0, 12).map(session => {
                          const tokens = session.days.reduce((sum, d) => sum + d.totalTokens, 0);
                          const pricedDays = session.days.filter(d => d.estimatedCostUsd !== null);
                          const cost = pricedDays.length
                            ? pricedDays.reduce((sum, d) => sum + (d.estimatedCostUsd ?? 0), 0)
                            : null;
                          const agentName = catalog[session.agent]?.name ?? insights.format.agent(session.agent);
                          const label = sessionsHost.labels()[session.key]?.alias || session.title || session.subagentRole || `${agentName} 会话`;
                          return (
                            <SideRow
                              key={session.key}
                              onClick={() => openSession(session)}
                              lead={<AgentMark agent={session.agent} variant="icon" size={16} />}
                              tail={
                                <span className="flex shrink-0 items-center gap-2 pl-2 text-caption tabular-nums">
                                  <span className="text-muted-foreground">{compactTokens(tokens)}</span>
                                  <span className="font-medium text-foreground">{cost !== null ? "$" + cost.toFixed(2) : "未定价"}</span>
                                </span>
                              }
                            >
                              <span className="block truncate">{label}</span>
                            </SideRow>
                          );
                        })}
                      </div>
                    ))}
                  </div>
                ) : (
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
                        actions={
                          handoffCtx ? (
                            <AgentHandoffIconButton
                              label={`基于会话「${label}」生成新开干净会话交接单`}
                              handoffTag="session-row-handoff"
                              getPack={() =>
                                buildSessionCleanHandoff(handoffCtx, {
                                  focusSession: session,
                                  focusSessionTitle: label,
                                  focusSessionAgentName: agentName,
                                })
                              }
                            />
                          ) : undefined
                        }
                        below={
                          <span className="flex min-w-0 items-center gap-1.5 text-micro text-muted-foreground">
                            <span className="shrink-0">{agentName}</span>
                            {isSub && parentName ? (
                              <>
                                <span aria-hidden="true">·</span>
                                <span className="truncate">{"来自「" + parentName + "」"}</span>
                              </>
                            ) : null}
                            {hasMultipleWorktrees && wtMatch ? (
                              <>
                                <span aria-hidden="true">·</span>
                                <span className="truncate">{wtMatch.label}</span>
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
                )
              ) : (
                <EmptyState message="暂未检测到关联到此项目的会话记录。" />
              )}
            </div>
          </div>
        }
        second={budgetPane}
      />
      <PageAgentSurface page="projects.budget" projectId={project?.id ?? null} className="pj-page-surface-dock mx-3 mb-3 rounded-xl border border-border/50 bg-card px-4 py-3" />
    </div>
  );
}
