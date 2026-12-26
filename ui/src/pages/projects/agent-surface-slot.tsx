import { useMemo, useState } from "react";
import {
  IconAlertCircle,
  IconBook,
  IconCheck,
  IconChecklist,
  IconLayersSubtract,
  IconListCheck,
  IconPalette,
  IconTrash,
} from "@tabler/icons-react";
import {
  AgentMark,
  Button,
  DecisionRow,
  DeclarativeSurfaceRenderer,
  HairlineRow,
  HairlineSection,
  InlineConfirmAction,
  PlanTrack,
  TodoChecklist,
  TokenSwatchBoard,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  type SurfaceAction,
  type SurfacePageId,
  type WorkspaceItem,
  type WorkspaceItemKind,
  type WorkspaceItemStatus,
} from "@ui/data";
import { copyPlainText, formatRunWhen } from "./governance-panels";

const MOUNTED_PAGES = new Set<SurfacePageId>([
  "overview",
  "stats",
  "sessions",
  "sources",
  "settings",
  "projects.board",
  "projects.overview",
  "projects.git",
  "projects.governance",
  "projects.storage",
  "projects.github",
  "projects.budget",
]);

const KIND_LABEL: Record<WorkspaceItemKind, string> = {
  decision: "待你拍板",
  plan: "计划",
  todo: "未完任务",
  finding: "新发现",
  consensus: "共识风格",
  custom_block: "扩展视图",
};

const PAGE_LABEL: Record<string, string> = {
  "projects.board": "看板",
  "projects.governance": "代码检查",
  "projects.storage": "空间与产物",
  "projects.overview": "概览与文档",
  "projects.git": "Git",
  "projects.github": "GitHub",
  "projects.budget": "会话与预算",
  overview: "首页概览",
  stats: "统计",
  sessions: "会话",
  sources: "Agent 管理",
  settings: "设置",
};

function isClosedStatus(status: WorkspaceItemStatus): boolean {
  return (
    status === "resolved" ||
    status === "completed" ||
    status === "cancelled" ||
    status === "archived" ||
    status === "rejected"
  );
}

export function filterWorkspaceItems(
  items: WorkspaceItem[],
  opts: {
    page: SurfacePageId;
    projectId?: string | null;
    filterKind?: "all" | "decision" | "plan_todo" | "finding" | "consensus" | "custom";
    showClosed?: boolean;
    includeFallbackUnmounted?: boolean;
  },
): WorkspaceItem[] {
  const { page, projectId, filterKind = "all", showClosed = false, includeFallbackUnmounted = false } = opts;
  return items.filter(it => {
    if (projectId && it.projectId !== projectId) return false;
    const matchesPage =
      it.targetPage === page ||
      (includeFallbackUnmounted && !MOUNTED_PAGES.has(it.targetPage));
    if (!matchesPage) return false;
    if (!showClosed && isClosedStatus(it.status)) return false;
    if (filterKind === "decision") return it.kind === "decision";
    if (filterKind === "plan_todo") return it.kind === "plan" || it.kind === "todo";
    if (filterKind === "finding") return it.kind === "finding";
    if (filterKind === "consensus") return it.kind === "consensus";
    if (filterKind === "custom") return it.kind === "custom_block";
    return true;
  });
}

function priorityTone(priority: string): "error" | "warn" | "neutral" {
  if (priority === "p0" || priority === "p1") return "error";
  if (priority === "p2") return "warn";
  return "neutral";
}

function kindIcon(kind: WorkspaceItemKind) {
  switch (kind) {
    case "plan":
      return <IconChecklist size={14} aria-hidden="true" />;
    case "todo":
      return <IconListCheck size={14} aria-hidden="true" />;
    case "finding":
      return <IconAlertCircle size={14} aria-hidden="true" />;
    case "consensus":
      return <IconPalette size={14} aria-hidden="true" />;
    default:
      return <IconLayersSubtract size={14} aria-hidden="true" />;
  }
}

export interface AgentSurfaceSlotProps {
  page: SurfacePageId;
  items: WorkspaceItem[];
  projectId?: string | null;
  sectionTitle?: string;
  filterKind?: "all" | "decision" | "plan_todo" | "finding" | "consensus" | "custom";
  showClosed?: boolean;
  includeFallbackUnmounted?: boolean;
  onChanged: () => Promise<void> | void;
  onOpenFile?: (projectId: string, worktreeId: string | null, relPath: string, line?: number | null) => void;
  onNavigatePage?: (page: string) => void;
  onRunGovernanceTier?: (tier: "quick" | "pre_commit" | "full") => void;
  onOpenStylePanel?: () => void;
  onBuildHandoff?: (sessionKey?: string | null) => void;
  onOpenAddLesson?: () => void;
  onOpenAgentTerminal?: (agentId: string, projectId: string, worktreeId: string | null) => void;
}

/**
 * Reusable program-level slot that renders Agent-published findings, plans,
 * decisions, style consensus, unfinished todos, and safe declarative Kit blocks
 * for any registered page. Renders nothing when no matching items exist.
 */
export function AgentSurfaceSlot({
  page,
  items,
  projectId,
  sectionTitle,
  filterKind = "all",
  showClosed = false,
  includeFallbackUnmounted = false,
  onChanged,
  onOpenFile,
  onNavigatePage,
  onRunGovernanceTier,
  onOpenStylePanel,
  onBuildHandoff,
  onOpenAddLesson,
  onOpenAgentTerminal,
}: AgentSurfaceSlotProps) {
  const bridge = getProjectBridge();
  const [busyId, setBusyId] = useState<string | null>(null);

  const handlePromoteFinding = async (item: WorkspaceItem) => {
    if (!bridge?.meshFindingPromoteLesson) return;
    setBusyId(item.id);
    try {
      const res = await bridge.meshFindingPromoteLesson(item.projectId, item.id);
      if (res.ok) {
        toast.show("已将该条发现沉淀入项目错题本");
        await onChanged();
      } else {
        toast.show("记入错题本失败", { tone: "warn" });
      }
    } finally {
      setBusyId(null);
    }
  };

  const visibleItems = useMemo(
    () =>
      filterWorkspaceItems(items, {
        page,
        projectId,
        filterKind,
        showClosed,
        includeFallbackUnmounted,
      }),
    [items, projectId, page, includeFallbackUnmounted, showClosed, filterKind],
  );

  if (visibleItems.length === 0) return null;

  const pendingDecisions = visibleItems.filter(
    i => i.kind === "decision" && i.status === "pending_human",
  );
  const decidedDecisions = visibleItems.filter(
    i => i.kind === "decision" && i.status !== "pending_human",
  );
  const plansAndTodos = visibleItems.filter(i => i.kind === "plan" || i.kind === "todo");
  const findings = visibleItems.filter(i => i.kind === "finding");
  const consensusItems = visibleItems.filter(i => i.kind === "consensus");
  const customBlocks = visibleItems.filter(i => i.kind === "custom_block");

  const handleStatus = async (item: WorkspaceItem, status: WorkspaceItemStatus) => {
    if (!bridge?.meshWorkspaceRespond) return;
    setBusyId(item.id);
    try {
      const res = await bridge.meshWorkspaceRespond(item.projectId, item.id, {
        action: "status",
        status,
      });
      if (res.ok) await onChanged();
      else toast.show("更新状态失败，请重试", { tone: "warn" });
    } finally {
      setBusyId(null);
    }
  };

  const handleDelete = async (item: WorkspaceItem) => {
    if (!bridge?.meshWorkspaceDelete) return;
    setBusyId(item.id);
    try {
      const res = await bridge.meshWorkspaceDelete(item.projectId, item.id);
      if (res.ok) {
        toast.show("已移除");
        await onChanged();
      } else {
        toast.show("移除失败，请重试", { tone: "warn" });
      }
    } finally {
      setBusyId(null);
    }
  };

  const handleToggleStep = async (item: WorkspaceItem, stepId: string, done: boolean) => {
    if (!bridge?.meshWorkspaceRespond) return;
    setBusyId(item.id);
    try {
      const res = await bridge.meshWorkspaceRespond(item.projectId, item.id, {
        action: "toggle_step",
        stepId,
        done,
      });
      if (res.ok) await onChanged();
      else toast.show("更新步骤状态失败，请重试", { tone: "warn" });
    } finally {
      setBusyId(null);
    }
  };

  const handleDecisionRespond = async (
    item: WorkspaceItem,
    res: { status: "approved" | "deferred" | "rejected"; chosenOptionId: string | null; userNote: string },
  ): Promise<boolean> => {
    if (!bridge?.meshWorkspaceRespond) return false;
    setBusyId(item.id);
    try {
      const reply = await bridge.meshWorkspaceRespond(item.projectId, item.id, {
        action: "decision",
        status: res.status,
        chosenOptionId: res.chosenOptionId,
        userNote: res.userNote,
      });
      if (reply.ok) {
        toast.show("决定已保存，Agent 可直接读取");
        await onChanged();
        return true;
      }
      toast.show("保存决定失败，请重试", { tone: "warn" });
      return false;
    } finally {
      setBusyId(null);
    }
  };

  const handleSurfaceAction = async (item: WorkspaceItem, act: SurfaceAction) => {
    switch (act.intent) {
      case "copy_text":
        if (act.value) await copyPlainText(act.value, "已复制");
        return;
      case "open_file":
        if (act.value && onOpenFile) onOpenFile(item.projectId, item.worktreeId ?? null, act.value, act.line);
        return;
      case "navigate_page":
        if (act.value && onNavigatePage) onNavigatePage(act.value);
        return;
      case "resolve_item":
        await handleStatus(item, "resolved");
        return;
      case "dismiss_item":
        await handleStatus(item, "archived");
        return;
      case "run_governance_tier": {
        const tier = act.value === "full" || act.value === "pre_commit" ? act.value : "quick";
        onRunGovernanceTier?.(tier);
        return;
      }
      case "open_storage_cleanup":
        onNavigatePage?.("projects.storage");
        return;
      case "open_style_panel":
        onOpenStylePanel?.();
        return;
      case "refresh_view":
        await onChanged();
        return;
      case "build_handoff":
        onBuildHandoff?.(act.value ?? null);
        return;
      case "add_lesson":
        onOpenAddLesson?.();
        return;
      case "open_agent_terminal": {
        const targetAgent = act.value?.trim() || "claude";
        if (onOpenAgentTerminal) {
          onOpenAgentTerminal(targetAgent, item.projectId, item.worktreeId ?? null);
        } else if (bridge?.meshLaunchAgentTerminal) {
          const res = await bridge.meshLaunchAgentTerminal(item.projectId, targetAgent, {
            worktreeId: item.worktreeId ?? null,
          });
          if (!res.ok) toast.show("启动 Agent 终端失败", { tone: "warn" });
        }
        return;
      }
      default:
        return;
    }
  };

  const renderGenericItem = (item: WorkspaceItem) => {
    const closed = isClosedStatus(item.status);
    const foreignPage = item.targetPage !== page ? PAGE_LABEL[item.targetPage] ?? item.targetPage : null;
    const isBusy = busyId === item.id;

    return (
      <HairlineRow
        key={item.id}
        leading={kindIcon(item.kind)}
        muted={closed}
        title={
          <span className="inline-flex flex-wrap items-center gap-2">
            <span>{item.title}</span>
            {item.priority !== "info" ? (
              <span className="kit-status-tag" data-tone={priorityTone(item.priority)}>
                {item.priority.toUpperCase()}
              </span>
            ) : null}
            {item.kind === "finding" && item.finding?.category ? (
              <span className="kit-status-tag">{item.finding.category}</span>
            ) : null}
            {foreignPage ? <span className="kit-status-tag">{foreignPage}</span> : null}
            {closed ? <span className="kit-status-tag" data-tone="ok">{"已完结"}</span> : null}
          </span>
        }
        subtitle={item.summary ?? item.plan?.goal ?? undefined}
        meta={
          <>
            <span className="inline-flex items-center gap-1">
              <AgentMark agent={item.sourceAgent} variant="icon" size={14} />
              <span>{item.sourceAgent}</span>
            </span>
            {item.projectName && !projectId ? <span>{item.projectName}</span> : null}
            <span>{formatRunWhen(item.updatedAt)}</span>
            {item.finding?.file && onOpenFile ? (
              <button
                type="button"
                className="kit-file-link font-mono"
                onClick={() => onOpenFile(item.projectId, item.worktreeId ?? null, item.finding!.file!, item.finding?.line)}
              >
                {item.finding.line ? `${item.finding.file}:${item.finding.line}` : item.finding.file}
              </button>
            ) : null}
          </>
        }
        trailing={
          <>
            {item.kind === "finding" && !item.finding?.promotedLessonId && bridge?.meshFindingPromoteLesson ? (
              <Button
                variant="ghost"
                size="compact"
                leadingIcon={IconBook}
                loading={isBusy}
                onClick={() => void handlePromoteFinding(item)}
              >
                {"入错题本"}
              </Button>
            ) : item.kind === "finding" && item.finding?.promotedLessonId ? (
              <span className="pj-pill pj-pill-ok shrink-0">{"已入错题本"}</span>
            ) : null}
            {!closed ? (
              <Button
                variant="ghost"
                size="compact"
                leadingIcon={IconCheck}
                loading={isBusy}
                onClick={() => void handleStatus(item, item.kind === "plan" || item.kind === "todo" ? "completed" : "resolved")}
              >
                {"完成"}
              </Button>
            ) : null}
            <InlineConfirmAction
              label="移除"
              confirmLabel="确认移除"
              busy={isBusy}
              onConfirm={() => handleDelete(item)}
            />
          </>
        }
      >
        {item.finding &&
        (item.finding.selector ||
          (item.finding.componentStack && item.finding.componentStack.length > 0) ||
          item.finding.viewport ||
          item.finding.animationTimestampMs != null) ? (
          <div className="mb-1 flex flex-wrap items-center gap-1.5 text-micro">
            {item.finding.componentStack && item.finding.componentStack.length > 0 ? (
              <span
                className="kit-status-tag max-w-full truncate font-mono"
                title={item.finding.componentStack.join(" > ")}
              >
                {item.finding.componentStack.join(" > ")}
              </span>
            ) : null}
            {item.finding.selector ? (
              <span
                className="kit-status-tag max-w-full truncate font-mono"
                title={item.finding.selector}
              >
                {item.finding.selector}
              </span>
            ) : null}
            {item.finding.viewport ? (
              <span className="kit-status-tag tabular-nums">{item.finding.viewport}</span>
            ) : null}
            {item.finding.animationTimestampMs != null ? (
              <span className="kit-status-tag font-mono tabular-nums">
                {`${item.finding.animationTimestampMs}ms${item.finding.playbackRate ? ` · ${item.finding.playbackRate}×` : ""}`}
              </span>
            ) : null}
          </div>
        ) : null}

        {item.finding && (item.finding.observed || item.finding.expected || item.finding.suggestedFix) ? (
          <div className="flex flex-col gap-1 text-micro text-muted-foreground">
            {item.finding.observed ? <span>{`现象：${item.finding.observed}`}</span> : null}
            {item.finding.expected ? <span>{`预期：${item.finding.expected}`}</span> : null}
            {item.finding.suggestedFix ? <span className="text-foreground">{`建议：${item.finding.suggestedFix}`}</span> : null}
          </div>
        ) : null}

        {item.plan ? (
          <PlanTrack
            goal={item.summary ? undefined : item.plan.goal}
            steps={item.plan.steps}
            onToggleStep={(sid, next) => void handleToggleStep(item, sid, next)}
          />
        ) : null}

        {item.todo ? (
          <TodoChecklist
            items={item.todo.checklist}
            blockedBy={item.todo.blockedBy}
            handoffNote={item.todo.handoffNote}
            onToggleItem={(cid, next) => void handleToggleStep(item, cid, next)}
          />
        ) : null}

        {item.consensus ? (
          <TokenSwatchBoard
            rules={item.consensus.rules}
            tokens={item.consensus.tokens}
          />
        ) : null}

        {item.blocks.length > 0 ? (
          <div className="mt-1">
            <DeclarativeSurfaceRenderer
              blocks={item.blocks}
              onOpenFile={
                onOpenFile
                  ? (relPath, line) => onOpenFile(item.projectId, item.worktreeId ?? null, relPath, line)
                  : undefined
              }
              onAction={act => void handleSurfaceAction(item, act)}
            />
          </div>
        ) : null}
      </HairlineRow>
    );
  };

  // Compact single-section layout for embedded workbench pages (governance / storage).
  if (sectionTitle) {
    return (
      <div data-agent-surface-slot={page}>
        <HairlineSection title={sectionTitle} count={visibleItems.length}>
          {visibleItems.map(item =>
            item.kind === "decision" ? (
              <DecisionRow
                key={item.id}
                title={item.title}
                question={item.decision?.question}
                context={item.decision?.context ?? item.summary}
                sourceAgent={item.sourceAgent}
                status={item.status}
                options={item.decision?.options ?? []}
                chosenOptionId={item.decision?.chosenOptionId}
                userNote={item.decision?.userNote}
                meta={formatRunWhen(item.updatedAt)}
                busy={busyId === item.id}
                onRespond={res => handleDecisionRespond(item, res)}
                onDelete={() => handleDelete(item)}
              />
            ) : (
              renderGenericItem(item)
            ),
          )}
        </HairlineSection>
      </div>
    );
  }

  // Categorized sections for the main Board view.
  return (
    <div className="flex flex-col" data-agent-surface-slot={page}>
      {pendingDecisions.length > 0 ? (
        <HairlineSection title={KIND_LABEL.decision} count={pendingDecisions.length}>
          {pendingDecisions.map(item => (
            <DecisionRow
              key={item.id}
              title={item.title}
              question={item.decision?.question}
              context={item.decision?.context ?? item.summary}
              sourceAgent={item.sourceAgent}
              status={item.status}
              options={item.decision?.options ?? []}
              chosenOptionId={item.decision?.chosenOptionId}
              userNote={item.decision?.userNote}
              meta={formatRunWhen(item.updatedAt)}
              busy={busyId === item.id}
              onRespond={res => handleDecisionRespond(item, res)}
              onDelete={() => handleDelete(item)}
            />
          ))}
        </HairlineSection>
      ) : null}

      {decidedDecisions.length > 0 ? (
        <HairlineSection title="拍板记录" count={decidedDecisions.length}>
          {decidedDecisions.map(item => (
            <DecisionRow
              key={item.id}
              title={item.title}
              question={item.decision?.question}
              context={item.decision?.context ?? item.summary}
              sourceAgent={item.sourceAgent}
              status={item.status}
              options={item.decision?.options ?? []}
              chosenOptionId={item.decision?.chosenOptionId}
              userNote={item.decision?.userNote}
              meta={formatRunWhen(item.updatedAt)}
              busy={busyId === item.id}
              onRespond={res => handleDecisionRespond(item, res)}
              onDelete={() => handleDelete(item)}
            />
          ))}
        </HairlineSection>
      ) : null}

      {plansAndTodos.length > 0 ? (
        <HairlineSection title="计划与未完任务" count={plansAndTodos.length}>
          {plansAndTodos.map(renderGenericItem)}
        </HairlineSection>
      ) : null}

      {findings.length > 0 ? (
        <HairlineSection title={KIND_LABEL.finding} count={findings.length}>
          {findings.map(renderGenericItem)}
        </HairlineSection>
      ) : null}

      {consensusItems.length > 0 ? (
        <HairlineSection
          title={KIND_LABEL.consensus}
          count={consensusItems.length}
          action={
            onOpenStylePanel ? (
              <Button variant="ghost" size="compact" onClick={onOpenStylePanel}>
                {"界面风格"}
              </Button>
            ) : undefined
          }
        >
          {consensusItems.map(renderGenericItem)}
        </HairlineSection>
      ) : null}

      {customBlocks.length > 0 ? (
        <HairlineSection title="自定义空间模块" count={customBlocks.length}>
          {customBlocks.map(renderGenericItem)}
        </HairlineSection>
      ) : null}
    </div>
  );
}

export { IconTrash };
