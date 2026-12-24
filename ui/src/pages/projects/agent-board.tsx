import { useMemo, useState } from "react";
import {
  IconArrowRight,
  IconBook,
  IconChecklist,
  IconCopy,
  IconEye,
  IconPlugConnected,
  IconRefresh,
  IconShieldCheck,
  IconSparkles,
  IconTerminal2,
  IconTrash,
} from "@tabler/icons-react";
import {
  AgentAvatarStack,
  AgentMark,
  Button,
  Disclosure,
  EmptyState,
  Segmented,
  Sheet,
  TaskStageCard,
  formatBytes,
  toast,
  type TaskAgentChip,
  type TaskStageItem,
} from "@ui/kit";
import {
  getProjectBridge,
  type ActionBoardSnapshot,
  type DerivedWorktreeSeat,
  type MeshSnapshot,
  type PlaybookEntry,
  type ProjectEntry,
  type ReviewProfile,
  type ReviewSession,
  type ScorecardEvaluation,
  type ScorecardInput,
} from "@ui/data";
import { ActionBoard } from "./action-board";
import { copyPlainText, formatRunWhen } from "./governance-panels";
import { McpConnectSheet } from "./mcp-connect-sheet";
import { PlaybookLibrarySheet } from "./playbook-library-sheet";
import { ReviewDrawer } from "./review-drawer";
import type { TimelineSheetTarget } from "./timeline-sheet";

type BoardLens = "mesh" | "worktrees";

const PROFILE_BADGE: Record<ReviewProfile, string> = {
  frontend: "前端视觉与动效",
  release: "发版 7 道终审",
  backend: "后端契约并发",
  fast: "快速增量审查",
  custom: "自定义剧本",
};

const SCORECARD_FIELDS: { key: keyof ScorecardInput; label: string; hint: string }[] = [
  { key: "outcomeImpact", label: "产出影响", hint: "用户可见价值（1 低 – 5 高）" },
  { key: "projectValue", label: "项目长期价值", hint: "是否值得投入（1 低 – 5 高）" },
  { key: "verificationConfidence", label: "验证信心", hint: "改完能否客观实测（<=2 禁止盲改）" },
  { key: "contextCompleteness", label: "上下文完整度", hint: "需求与验收是否明确" },
  { key: "boundaryRisk", label: "越界风险", hint: "是否涉及核心契约或受保护文件（>=4 升 Full）" },
  { key: "reversibility", label: "可逆性", hint: "出错后回滚难易（5 最易回滚）" },
  { key: "scopeBreadth", label: "影响广度", hint: "跨模块修改范围" },
];

function stagesForReviewSession(session: ReviewSession): TaskStageItem[] {
  const latest = session.rounds[session.rounds.length - 1];
  const submitted = Boolean(latest?.submittedAt);
  const hasReceipt = Boolean(latest?.receipts?.length);
  const signed = Boolean(session.signoff && session.signoff.verdict !== "no_go");
  const escalated = session.status === "escalated";
  const agent = latest?.reviewerAgent ?? undefined;

  return [
    {
      id: "packet",
      label: `客观审查包 · ${session.projectName}`,
      detail: session.branch ? `分支 ${session.branch} · 第 ${session.currentRound}/${session.maxRounds} 轮` : `第 ${session.currentRound}/${session.maxRounds} 轮`,
      status: "done",
    },
    {
      id: "audit",
      label: submitted ? `独立只读审计（P0 ${session.counts.p0} · P1 ${session.counts.p1} · P2 ${session.counts.p2}）` : "等待 Agent 领单只读审计",
      liveText: "等待外部 Agent 通过 MCP 回传 Fix Ledger…",
      status: escalated ? "fail" : submitted ? "done" : "active",
      agent,
      branched: escalated || session.counts.openBlocking > 0,
    },
    {
      id: "fix",
      label: hasReceipt
        ? `已交修复回执（待独立复验）`
        : session.counts.openBlocking > 0
          ? `待修复 ${session.counts.openBlocking} 项阻塞问题`
          : "无阻塞修复项",
      liveText: "修复根因并清扫全仓同类项…",
      status: signed
        ? "done"
        : escalated
          ? "fail"
          : session.status === "awaiting_fix"
            ? "active"
            : hasReceipt || (submitted && session.counts.openBlocking === 0)
              ? "done"
              : "pending",
      retries: (session.counts.reopened > 0 || session.counts.regression > 0 || (session.currentRound > 1 && session.counts.openBlocking > 0))
        ? session.currentRound
        : undefined,
      branched: session.counts.reopened > 0 || session.counts.regression > 0,
    },
    {
      id: "signoff",
      label: signed
        ? session.signoff?.verdict === "conditional_go"
          ? "CONDITIONAL GO · 有条件放行"
          : "GO · 独立终审签核通过"
        : session.stale
          ? "代码已变动 · 需重新复验"
          : "最终签核（GO / CONDITIONAL GO / NO-GO）",
      status: signed && !session.stale ? "done" : session.stale ? "fail" : session.status === "awaiting_reverify" ? "active" : "pending",
      agent: session.signoff?.signedBy ?? agent,
    },
  ];
}

export function AgentBoard({
  project,
  projects,
  meshSnapshot,
  meshLoading,
  boardSnapshot,
  boardLoading,
  query,
  onRefreshMesh,
  onOpenSeat,
  onOpenTimeline,
  onCopySeatHandoff,
  onNavigateStorage,
  onNavigateGovernance,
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
  onOpenSeat: (seat: DerivedWorktreeSeat) => void;
  onOpenTimeline: (target: TimelineSheetTarget) => void;
  onCopySeatHandoff: (seat: DerivedWorktreeSeat) => void;
  onNavigateStorage: () => void;
  onNavigateGovernance: () => void;
  onOpenFile?: (projectId: string, worktreeId: string | null, appId: string, relPath: string, line?: number | null) => void;
}) {
  const bridge = getProjectBridge();
  const [lens, setLens] = useState<BoardLens>("mesh");
  const [connectOpen, setConnectOpen] = useState(false);
  const [libraryOpen, setLibraryOpen] = useState(false);
  const [scorecardOpen, setScorecardOpen] = useState(false);
  const [selectedSessionId, setSelectedSessionId] = useState<string | null>(null);
  const [startingKey, setStartingKey] = useState<string | null>(null);
  const [cleaningOrphan, setCleaningOrphan] = useState(false);
  const [scoreInput, setScoreInput] = useState<ScorecardInput>({
    outcomeImpact: 4,
    projectValue: 4,
    verificationConfidence: 4,
    contextCompleteness: 4,
    boundaryRisk: 2,
    reversibility: 4,
    scopeBreadth: 2,
  });
  const [scoreEval, setScoreEval] = useState<ScorecardEvaluation | null>(null);

  const activeProject = project ?? projects[0] ?? null;
  const agents = meshSnapshot?.agents ?? [];
  const connectedAgents = useMemo(() => agents.filter(a => a.mcpConnected), [agents]);
  const connectedChips: TaskAgentChip[] = useMemo(
    () => connectedAgents.map(a => ({ id: a.agent, agent: a.agent, label: a.label })),
    [connectedAgents],
  );

  const needle = query.trim().toLowerCase();
  const sessions = useMemo(() => {
    const raw = meshSnapshot?.sessions ?? [];
    if (!needle) return raw;
    return raw.filter(s =>
      s.title.toLowerCase().includes(needle) ||
      s.projectName.toLowerCase().includes(needle) ||
      (s.branch ?? "").toLowerCase().includes(needle) ||
      s.sessionId.toLowerCase().includes(needle) ||
      s.playbookId.toLowerCase().includes(needle),
    );
  }, [meshSnapshot?.sessions, needle]);

  const activeSessions = useMemo(
    () => sessions.filter(s => s.status !== "signed_off" || s.stale),
    [sessions],
  );
  const signedSessions = useMemo(
    () => sessions.filter(s => s.status === "signed_off" && !s.stale),
    [sessions],
  );
  const featuredSession = activeSessions[0] ?? sessions[0] ?? null;
  const secondarySessions = useMemo(
    () => sessions.filter(s => s.sessionId !== featuredSession?.sessionId),
    [sessions, featuredSession?.sessionId],
  );

  const selectedSession = useMemo(
    () => sessions.find(s => s.sessionId === selectedSessionId) ?? null,
    [sessions, selectedSessionId],
  );

  const activities = meshSnapshot?.activities ?? [];
  const latestActivity = activities[0] ?? null;
  const orphanBytes = meshSnapshot?.orphanCargo.bytes ?? 0;
  const orphanCount = meshSnapshot?.orphanCargo.count ?? 0;

  const worktreeActiveCount =
    (boardSnapshot?.counts.working ?? 0) +
    (boardSnapshot?.counts.needsYou ?? 0) +
    (boardSnapshot?.counts.inReview ?? 0) +
    (boardSnapshot?.counts.ready ?? 0);

  const startReview = async (profile: ReviewProfile, playbook?: PlaybookEntry) => {
    if (!activeProject || !bridge?.meshOpenReview) {
      toast.show("请先在左上角选择或添加一个本地项目", { tone: "warn" });
      return;
    }
    const busyTag = playbook?.id ?? profile;
    setStartingKey(busyTag);
    try {
      const res = await bridge.meshOpenReview(activeProject.id, {
        profile,
        playbookId: playbook?.id ?? null,
        title: playbook?.title ?? null,
      });
      if (!res.ok) {
        toast.show("创建审查会话失败，请重试", { tone: "warn" });
        return;
      }
      await copyPlainText(
        res.directive.shortPrompt,
        `已开启「${res.session.title}」并复制 4 行 MCP 指令，粘贴给外部 Agent 即可开始`,
      );
      setSelectedSessionId(res.session.sessionId);
      setLens("mesh");
      await onRefreshMesh();
    } finally {
      setStartingKey(null);
    }
  };

  const handleCopyCleanupDirective = async () => {
    if (!activeProject || !bridge?.meshCleanupDirective) {
      onNavigateStorage();
      return;
    }
    setStartingKey("cleanup");
    try {
      const res = await bridge.meshCleanupDirective(activeProject.id);
      if (res.ok) {
        await copyPlainText(
          res.directive.shortPrompt,
          "已复制 MCP 过期产物审计与清理指令（默认两步确认，不删源码）",
        );
      } else {
        onNavigateStorage();
      }
    } finally {
      setStartingKey(null);
    }
  };

  const handleCleanOrphans = async () => {
    if (!bridge?.meshCleanOrphanCargo || cleaningOrphan) return;
    setCleaningOrphan(true);
    try {
      const res = await bridge.meshCleanOrphanCargo();
      if (res.ok) {
        toast.show(
          res.deleted > 0
            ? `已安全清理 ${res.deleted} 份历史临时编译缓存，释放 ${formatBytes(res.freedBytes)}`
            : "当前无历史孤儿编译缓存",
        );
        await onRefreshMesh();
      }
    } finally {
      setCleaningOrphan(false);
    }
  };

  const handleRunScorecard = async () => {
    if (!bridge?.meshScorecardEvaluate) return;
    const res = await bridge.meshScorecardEvaluate(scoreInput);
    if (res.ok) {
      setScoreEval(res.evaluation);
    }
  };

  return (
    <div className="pj-mesh-canvas" data-agent-board>
      <div className="pj-mesh-inner">
        {/* Top Pulse Bar: Native MCP Server Readiness + Connected Agents + Quick Sheets */}
        <section className="pj-mesh-pulse" aria-label="Helm 原生 MCP 连接状态">
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1.5">
            <div className="flex items-center gap-2">
              <span
                className="pj-status-dot"
                data-tone={connectedAgents.length > 0 ? "ok" : "warn"}
                aria-hidden="true"
              />
              <span className="text-caption font-semibold text-foreground">{"Helm 原生 MCP"}</span>
              <span className="text-micro text-muted-foreground tabular-nums">
                {connectedAgents.length > 0
                  ? `已连 ${connectedAgents.length} 个 Agent`
                  : "未连接外部 Agent"}
              </span>
            </div>

            {connectedChips.length > 0 ? (
              <button
                type="button"
                className="cursor-pointer border-0 bg-transparent p-0"
                onClick={() => setConnectOpen(true)}
                title="管理 MCP 与运行时护栏连接"
              >
                <AgentAvatarStack items={connectedChips} size={20} max={5} />
              </button>
            ) : null}

            {latestActivity ? (
              <span className="min-w-0 truncate text-micro text-muted-foreground" title={latestActivity.summary}>
                {`最近：${latestActivity.summary} · ${formatRunWhen(latestActivity.timestamp)}`}
              </span>
            ) : (
              <span className="min-w-0 truncate text-micro text-muted-foreground">
                {"外部 Agent 可通过 MCP 自主调用代码检查、过期产物清理与独立视觉审查"}
              </span>
            )}
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconPlugConnected}
              onClick={() => setConnectOpen(true)}
            >
              {`连接管理 (${connectedAgents.length}/${agents.length || 6})`}
            </Button>
            <Button
              variant="ghost"
              size="compact"
              leadingIcon={IconBook}
              onClick={() => setLibraryOpen(true)}
            >
              {"剧本与视觉库"}
            </Button>
          </div>
        </section>

        {/* Vibe Coding 4-Scenario One-Click Guard Strip */}
        <section className="pj-mesh-launch-grid" aria-label="Vibe Coding 一键护航场景">
          <button
            type="button"
            className="pj-mesh-launch-card"
            disabled={startingKey === "frontend"}
            onClick={() => void startReview("frontend")}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="flex items-center gap-2 text-caption font-semibold text-foreground">
                <IconSparkles size={15} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span>{"前端 UI & Motion 精审"}</span>
              </span>
              <span className="text-micro text-muted-foreground">{"4 轮闭环"}</span>
            </div>
            <p className="mt-1.5 text-micro text-muted-foreground">
              {"注入 Apple 动效/字体/悬停红线与 dom-audit.js 量化探针，借外部 Agent 真浏览器严格把关"}
            </p>
            <span className="pj-mesh-launch-cta">
              <span>{startingKey === "frontend" ? "正在生成…" : "一键发起并复制 MCP 指令"}</span>
              <IconArrowRight size={12} aria-hidden="true" />
            </span>
          </button>

          <button
            type="button"
            className="pj-mesh-launch-card"
            disabled={startingKey === "release"}
            onClick={() => void startReview("release")}
          >
            <div className="flex items-center justify-between gap-2">
              <span className="flex items-center gap-2 text-caption font-semibold text-foreground">
                <IconShieldCheck size={15} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span>{"发版 / 独立终审"}</span>
              </span>
              <span className="text-micro text-muted-foreground">{"GO / NO-GO"}</span>
            </div>
            <p className="mt-1.5 text-micro text-muted-foreground">
              {"按 review-loop-release 7 道门禁审计生产构建、回归测试与过时文案，同缺陷 2 轮自动熔断"}
            </p>
            <span className="pj-mesh-launch-cta">
              <span>{startingKey === "release" ? "正在生成…" : "发起发版独立终审"}</span>
              <IconArrowRight size={12} aria-hidden="true" />
            </span>
          </button>

          <div className="pj-mesh-launch-card" role="group" aria-label="过期产物一键瘦身">
            <div className="flex items-center justify-between gap-2">
              <span className="flex items-center gap-2 text-caption font-semibold text-foreground">
                <IconTrash size={15} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span>{"过期产物一键瘦身"}</span>
              </span>
              {orphanCount > 0 ? (
                <span className="pj-pill pj-pill-warn tabular-nums">{formatBytes(orphanBytes)}</span>
              ) : (
                <span className="text-micro text-muted-foreground">{"安全两步清理"}</span>
              )}
            </div>
            <p className="mt-1.5 text-micro text-muted-foreground">
              {orphanCount > 0
                ? `发现 ${orphanCount} 份历史治理编译缓存（${formatBytes(orphanBytes)}），或让 Agent 盘点项目 target/dist`
                : "让 Agent 盘点并两步安全清理 target / dist / 缓存目录，严格跳过源码与占用中文件"}
            </p>
            <div className="mt-auto flex flex-wrap items-center justify-between gap-2 pt-2.5">
              <div className="flex flex-wrap items-center gap-3">
                {orphanCount > 0 ? (
                  <Button variant="secondary" size="compact" loading={cleaningOrphan} onClick={() => void handleCleanOrphans()}>
                    {"清理孤儿缓存"}
                  </Button>
                ) : null}
                <button
                  type="button"
                  className="pj-mesh-launch-cta border-0 bg-transparent p-0"
                  disabled={startingKey === "cleanup"}
                  onClick={() => void handleCopyCleanupDirective()}
                >
                  <span>{startingKey === "cleanup" ? "正在生成…" : "交 Agent 体检"}</span>
                  <IconArrowRight size={12} aria-hidden="true" />
                </button>
              </div>
              <Button variant="ghost" size="compact" onClick={onNavigateStorage}>
                {"空间页"}
              </Button>
            </div>
          </div>

          <div className="pj-mesh-launch-card" role="group" aria-label="立项评估与视觉规范">
            <div className="flex items-center justify-between gap-2">
              <span className="flex items-center gap-2 text-caption font-semibold text-foreground">
                <IconChecklist size={15} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span>{"立项评估 & 视觉红线"}</span>
              </span>
              <span className="text-micro text-muted-foreground">{"7 维门禁"}</span>
            </div>
            <p className="mt-1.5 text-micro text-muted-foreground">
              {"改代码前量化评估 Lite/Standard/Full 档位，或查阅弹簧参数/字体速查与扩展社区剧本"}
            </p>
            <div className="mt-auto flex flex-wrap items-center justify-between gap-2 pt-2.5">
              <button
                type="button"
                className="pj-mesh-launch-cta border-0 bg-transparent p-0"
                onClick={() => setScorecardOpen(true)}
              >
                <span>{"7 维立项评估"}</span>
                <IconArrowRight size={12} aria-hidden="true" />
              </button>
              <Button variant="ghost" size="compact" onClick={onNavigateGovernance}>
                {"代码检查"}
              </Button>
            </div>
          </div>
        </section>

        {/* Main Stage Panel: Dual Lens (Review & Mesh Loops | Parallel Worktrees) */}
        <section className="pj-gov-panel" aria-label="Agent 协同主舞台">
          <div className="pj-gov-panel-bar">
            <Segmented
              size="compact"
              value={lens}
              onChange={v => setLens(v as BoardLens)}
              aria-label="切换看板视角"
              items={[
                {
                  value: "mesh",
                  label: "审查与任务闭环",
                  count: activeSessions.length > 0 ? `${activeSessions.length} 活跃` : sessions.length > 0 ? `${sessions.length}` : undefined,
                  countTone: activeSessions.some(s => s.status === "escalated" || s.counts.openBlocking > 0) ? "danger" : undefined,
                },
                {
                  value: "worktrees",
                  label: "并行工作树",
                  count: worktreeActiveCount > 0 ? `${worktreeActiveCount}` : undefined,
                },
              ]}
            />

            <div className="flex flex-wrap items-center gap-1.5">
              {lens === "mesh" ? (
                <>
                  <Button
                    variant="ghost"
                    size="compact"
                    loading={startingKey === "fast"}
                    onClick={() => void startReview("fast")}
                  >
                    {"+ 快速增量审查"}
                  </Button>
                  <Button
                    variant="ghost"
                    size="compact"
                    loading={startingKey === "backend"}
                    onClick={() => void startReview("backend")}
                  >
                    {"+ 后端审查"}
                  </Button>
                </>
              ) : null}
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconRefresh}
                loading={meshLoading}
                onClick={() => void onRefreshMesh()}
              >
                {"刷新"}
              </Button>
            </div>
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
                {/* Featured Active Review Session using Helm's signature frameless 2-zone TaskStageCard */}
                {featuredSession ? (
                  <TaskStageCard
                    data-task-stage="mesh-review-featured"
                    surface="inset"
                    layout="governance"
                    title={`${featuredSession.title} · ${featuredSession.projectName}`}
                    badge={`Round ${featuredSession.currentRound}/${featuredSession.maxRounds}`}
                    subtitle={
                      featuredSession.signoff
                        ? `${featuredSession.signoff.verdict.toUpperCase()} · ${featuredSession.signoff.summary}`
                        : featuredSession.escalationReason
                          ? featuredSession.escalationReason
                          : `剧本 ${featuredSession.playbookId} · P0 ${featuredSession.counts.p0} · P1 ${featuredSession.counts.p1} · P2 ${featuredSession.counts.p2}`
                    }
                    phase={
                      featuredSession.status === "escalated" || featuredSession.counts.openBlocking > 0 || featuredSession.stale
                        ? "fail"
                        : featuredSession.status === "signed_off"
                          ? "done"
                          : "running"
                    }
                    stages={stagesForReviewSession(featuredSession)}
                    agents={
                      featuredSession.rounds.at(-1)?.reviewerAgent
                        ? [{ id: featuredSession.rounds.at(-1)!.reviewerAgent!, agent: featuredSession.rounds.at(-1)!.reviewerAgent!, label: featuredSession.rounds.at(-1)!.reviewerAgent! }]
                        : connectedChips.slice(0, 3)
                    }
                    priority={
                      featuredSession.status === "escalated"
                        ? { label: "熔断待裁决", tone: "urgent" }
                        : featuredSession.stale
                          ? { label: "需复验", tone: "high" }
                          : featuredSession.status === "signed_off"
                            ? { label: featuredSession.signoff?.verdict === "conditional_go" ? "CONDITIONAL GO" : "GO 通过", tone: "ok" }
                            : { label: PROFILE_BADGE[featuredSession.profile], tone: "high" }
                    }
                    action={
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Button
                          variant="secondary"
                          size="compact"
                          leadingIcon={IconEye}
                          onClick={() => setSelectedSessionId(featuredSession.sessionId)}
                        >
                          {"查看账本与验收"}
                        </Button>
                        <Button
                          variant="ghost"
                          size="compact"
                          leadingIcon={IconCopy}
                          onClick={() =>
                            void copyPlainText(
                              `请通过 Helm MCP 处理会话 \`${featuredSession.sessionId}\`（项目 \`${featuredSession.projectId}\`，剧本 \`helm://playbooks/${featuredSession.playbookId}\`），完成后调用 \`helm_review_submit_ledger\` 与 \`helm_review_signoff\` 回传看板。`,
                              "已复制精简 MCP 协同指令",
                            )
                          }
                        >
                          {"复制指令"}
                        </Button>
                      </div>
                    }
                  />
                ) : (
                  <EmptyState
                    message="还没有进行中的独立审查会话。点击上方「前端 UI & Motion 精审」或「发版 / 独立终审」，一键通过 Helm MCP 让外部 Agent 跑完闭环并自动回传看板。"
                    action={
                      <Button
                        variant="primary"
                        size="compact"
                        leadingIcon={IconSparkles}
                        onClick={() => void startReview("frontend")}
                      >
                        {"发起首次前端 UI & Motion 精审"}
                      </Button>
                    }
                  />
                )}

                {/* Other Review Sessions — clean frameless hairline rows */}
                {secondarySessions.length > 0 ? (
                  <div className="pj-gov-section">
                    <div className="pj-gov-section-head">
                      <span className="text-caption font-semibold text-foreground">
                        {`更多审查记录 (${secondarySessions.length}) · 已签核 ${signedSessions.length}`}
                      </span>
                    </div>
                    <div className="flex flex-col">
                      {secondarySessions.map(s => {
                        const tone =
                          s.status === "escalated" || s.counts.openBlocking > 0
                            ? "error"
                            : s.stale || s.status === "awaiting_fix"
                              ? "warn"
                              : "ok";
                        const verdict = s.signoff?.verdict;
                        return (
                          <div key={s.sessionId} className="pj-gov-issue-row-wrap" data-review-row={s.sessionId}>
                            <div className="pj-gov-issue-row" data-tone={tone}>
                              <span className="pj-gov-row-icon" data-tone={tone} aria-hidden="true">
                                {verdict === "go" || verdict === "conditional_go" ? (
                                  <IconShieldCheck size={13} />
                                ) : (
                                  <IconSparkles size={13} />
                                )}
                              </span>
                              <button
                                type="button"
                                className="min-w-0 flex-1 cursor-pointer border-0 bg-transparent p-0 text-left outline-none focus-visible:underline"
                                onClick={() => setSelectedSessionId(s.sessionId)}
                              >
                                <div className="flex flex-wrap items-center gap-2">
                                  <span className="text-caption font-medium text-foreground">{s.title}</span>
                                  <span className="text-micro text-muted-foreground">{s.projectName}</span>
                                  <span className="text-micro text-muted-foreground tabular-nums">
                                    {`Round ${s.currentRound}/${s.maxRounds}`}
                                  </span>
                                  {verdict ? (
                                    <span className={`pj-pill ${verdict === "no_go" ? "pj-pill-error" : verdict === "conditional_go" ? "pj-pill-warn" : "pj-pill-ok"}`}>
                                      {verdict === "go" ? "GO" : verdict === "conditional_go" ? "CONDITIONAL GO" : "NO-GO"}
                                    </span>
                                  ) : null}
                                  {s.stale ? <span className="pj-pill pj-pill-warn">{"需复验"}</span> : null}
                                </div>
                                <p className="mt-0.5 truncate text-micro text-muted-foreground tabular-nums">
                                  {`P0 ${s.counts.p0} · P1 ${s.counts.p1} · P2 ${s.counts.p2} · 更新于 ${formatRunWhen(s.updatedAt)}`}
                                </p>
                              </button>
                              <div className="flex shrink-0 items-center gap-1.5">
                                <Button
                                  variant="ghost"
                                  size="compact"
                                  onClick={() => setSelectedSessionId(s.sessionId)}
                                >
                                  {"账本"}
                                </Button>
                              </div>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  </div>
                ) : null}

                {/* Compact Collapsible MCP / Hook Activity Feed */}
                {activities.length > 0 ? (
                  <div className="pj-gov-section">
                    <Disclosure
                      flush
                      summary={
                        <span className="flex items-center gap-2 text-caption font-semibold text-foreground">
                          <span>{`MCP 与运行时护栏动态 (${activities.length})`}</span>
                          <span className="text-micro font-normal text-muted-foreground">
                            {"外部 Agent 调用记录"}
                          </span>
                        </span>
                      }
                    >
                      <div className="flex flex-col pt-1">
                        {activities.slice(0, 10).map(act => (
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

        {/* Drawers & Sheets */}
        <McpConnectSheet
          open={connectOpen}
          onOpenChange={setConnectOpen}
          mcpBinary={meshSnapshot?.mcpBinary ?? "helm.exe"}
          agents={agents}
          projectName={activeProject?.name ?? null}
          onToggleMcp={async (agent, connect) => {
            if (!bridge?.meshConnectMcp) return;
            const res = await bridge.meshConnectMcp(agent, connect, activeProject?.id ?? null);
            if (res.ok) {
              toast.show(`${connect ? "已接入" : "已断开"} ${agent} 的 Helm MCP（原配置已自动备份）`);
              await onRefreshMesh();
            } else {
              toast.show("连接配置更新失败，请检查目标目录权限", { tone: "warn" });
            }
          }}
          onToggleHooks={async (agent, connect) => {
            if (!bridge?.meshConnectHooks || !activeProject) return;
            const res = await bridge.meshConnectHooks(agent, activeProject.id, connect);
            if (res.ok) {
              toast.show(`${connect ? "已开启" : "已关闭"}项目级运行时越界护栏 Hook`);
              await onRefreshMesh();
            } else {
              toast.show("更新 Hook 失败", { tone: "warn" });
            }
          }}
        />

        <PlaybookLibrarySheet
          open={libraryOpen}
          onOpenChange={setLibraryOpen}
          playbooks={meshSnapshot?.playbooks ?? []}
          playbooksDir={meshSnapshot?.playbooksDir ?? ""}
          domProbeJs={meshSnapshot?.visualRubric.domProbeJs ?? ""}
          onOpenPlaybooksDir={() => {
            void bridge?.meshOpenPlaybooksDir?.();
          }}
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
            void startReview(prof, pb);
          }}
        />

        <ReviewDrawer
          session={selectedSession}
          onClose={() => setSelectedSessionId(null)}
          onAdvanceRound={async sess => {
            if (!bridge?.meshOpenReview) return;
            const res = await bridge.meshOpenReview(sess.projectId, {
              worktreeId: sess.worktreeId,
              profile: sess.profile,
              playbookId: sess.playbookId,
              sessionId: sess.sessionId,
            });
            if (res.ok) {
              await copyPlainText(res.directive.shortPrompt, "已开启下一轮复验并复制 MCP 指令");
              await onRefreshMesh();
            }
          }}
          onDeleteSession={async sess => {
            if (!bridge?.meshDeleteReview) return;
            const res = await bridge.meshDeleteReview(sess.projectId, sess.sessionId);
            if (res.ok) {
              toast.show("已移除该审查记录");
              await onRefreshMesh();
            }
          }}
          onLaunchTerminal={async (sess, agent) => {
            if (!bridge?.meshLaunchAgentTerminal) return;
            const res = await bridge.meshLaunchAgentTerminal(sess.projectId, agent, {
              worktreeId: sess.worktreeId,
            });
            if (res.ok) toast.show(res.message);
            else toast.show("无法拉起终端，请检查本机终端环境", { tone: "warn" });
          }}
          onOpenFile={onOpenFile}
        />

        {/* 7-Dimension Sprint Decision Scorecard Sheet */}
        <Sheet
          open={scorecardOpen}
          onOpenChange={setScorecardOpen}
          size="lg"
          scrollable
          title="7 维立项评估（Lite / Standard / Full）"
          description="借鉴 template-advanced 工程门禁：动手改代码前 10 秒评估风险，避免验证信心不足时盲目大改。"
          footer={
            <div className="flex w-full justify-end gap-2">
              <Button variant="ghost" size="compact" onClick={() => setScorecardOpen(false)}>
                {"关闭"}
              </Button>
              <Button variant="primary" size="compact" leadingIcon={IconTerminal2} onClick={() => void handleRunScorecard()}>
                {"生成推荐档位"}
              </Button>
            </div>
          }
        >
          <div className="flex flex-col gap-3">
            {SCORECARD_FIELDS.map(field => (
              <div key={field.key} className="flex items-center justify-between gap-3 py-1">
                <div className="min-w-0 flex-1">
                  <span className="block text-caption font-medium text-foreground">{field.label}</span>
                  <span className="text-micro text-muted-foreground">{field.hint}</span>
                </div>
                <Segmented
                  size="compact"
                  value={String(scoreInput[field.key])}
                  onChange={v => setScoreInput(prev => ({ ...prev, [field.key]: Number(v) }))}
                  aria-label={field.label}
                  items={["1", "2", "3", "4", "5"].map(n => ({ value: n, label: n }))}
                />
              </div>
            ))}
            {scoreEval ? (
              <div className="pj-mesh-scope-box mt-2">
                <div className="flex flex-wrap items-center gap-2">
                  <span className={`pj-pill ${scoreEval.allowCodeEdits ? "pj-pill-ok" : "pj-pill-error"}`}>
                    {scoreEval.allowCodeEdits ? `推荐 ${scoreEval.mode.toUpperCase()} 档 · 允许开工` : "建议先补验证或上下文"}
                  </span>
                  {scoreEval.requiresIndependentReviewer ? (
                    <span className="pj-pill pj-pill-warn">{"需启用独立只读审查"}</span>
                  ) : null}
                  {scoreEval.requiresRollbackPlan ? (
                    <span className="pj-pill pj-pill-warn">{"需保留回滚方案"}</span>
                  ) : null}
                </div>
                {scoreEval.blockers.map((b, i) => (
                  <p key={`b-${i}`} className="mt-1.5 text-micro pj-tone-error">{b}</p>
                ))}
                {scoreEval.recommendations.map((r, i) => (
                  <p key={`r-${i}`} className="mt-1 text-micro text-muted-foreground">{r}</p>
                ))}
              </div>
            ) : null}
          </div>
        </Sheet>
      </div>
    </div>
  );
}
