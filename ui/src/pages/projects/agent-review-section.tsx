import { useState } from "react";
import {
  IconCopy,
  IconEye,
  IconPlugConnected,
  IconShieldCheck,
  IconSparkles,
} from "@tabler/icons-react";
import {
  Button,
  HairlineRow,
  HairlineSection,
  InlineConfirmAction,
  Sheet,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  type AgentMcpStatus,
  type ReviewProfile,
  type ReviewSession,
  type ReviewSessionStatus,
} from "@ui/data";
import { copyPlainText, formatRunWhen } from "./governance-panels";

const STATUS_META: Record<
  ReviewSessionStatus,
  { label: string; tone: "neutral" | "ok" | "warn" | "error" | "accent" }
> = {
  waiting_for_agent: { label: "待 Agent 接单", tone: "neutral" },
  open: { label: "待 Agent 接单", tone: "neutral" },
  in_progress: { label: "审查中", tone: "accent" },
  awaiting_fix: { label: "待修复", tone: "warn" },
  awaiting_reverify: { label: "待复验", tone: "warn" },
  signed_off: { label: "已通过", tone: "ok" },
  escalated: { label: "需你决定", tone: "error" },
  cancelled: { label: "已取消", tone: "neutral" },
};

export function isCancellableReview(status: ReviewSessionStatus): boolean {
  return (
    status === "waiting_for_agent" ||
    status === "open" ||
    status === "in_progress" ||
    status === "awaiting_fix" ||
    status === "awaiting_reverify" ||
    status === "escalated"
  );
}

export function buildReviewHandoffPrompt(session: ReviewSession): string {
  return `请通过 Helm MCP 接手项目「${session.projectName}」的审查单 ${session.sessionId}（第 ${session.currentRound}/${session.maxRounds} 轮），按对应规范审查并回传结果。`;
}

/**
 * Shown when the user tries to start an Agent review or space checkup
 * while zero external Agents are connected to Helm. Prevents creating
 * fake "running" sessions behind the user's back.
 */
export function UnconnectedAgentPrompt({
  open,
  actionTitle,
  onOpenChange,
  onOpenConnect,
  onProceedManualCopy,
}: {
  open: boolean;
  actionTitle: string;
  onOpenChange: (open: boolean) => void;
  onOpenConnect: () => void;
  onProceedManualCopy: () => Promise<void> | void;
}) {
  const [copying, setCopying] = useState(false);

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      size="sm"
      scrollable={false}
      title="尚未连接外部 Agent"
      description={`要执行「${actionTitle}」，需要先连接至少一个本机 AI 工具。连接后 Helm 会自动把审查结果同步回界面。`}
      footer={
        <div className="flex w-full flex-wrap items-center justify-between gap-2">
          <Button
            variant="ghost"
            size="compact"
            leadingIcon={IconCopy}
            loading={copying}
            onClick={async () => {
              setCopying(true);
              try {
                await onProceedManualCopy();
                onOpenChange(false);
              } finally {
                setCopying(false);
              }
            }}
          >
            {"仅复制指令手动发"}
          </Button>
          <Button
            variant="primary"
            size="compact"
            leadingIcon={IconPlugConnected}
            onClick={() => {
              onOpenChange(false);
              onOpenConnect();
            }}
          >
            {"去连接 Agent"}
          </Button>
        </div>
      }
    >
      <p className="text-caption text-muted-foreground">
        {"未连接时不会在后台启动任何审查，也不会消耗额度。支持自动识别并一键接入本机已安装的 AI 编程工具。"}
      </p>
    </Sheet>
  );
}

/**
 * Native review-session section embedded directly inside the Code Checks page
 * so users never have to bounce between duplicate review surfaces.
 */
export function GovernanceAgentReviews({
  sessions,
  agents,
  onInspectSession,
  onRefreshMesh,
}: {
  sessions: ReviewSession[];
  agents: AgentMcpStatus[];
  onInspectSession: (session: ReviewSession) => void;
  onRefreshMesh: () => Promise<void> | void;
}) {
  const bridge = getProjectBridge();
  const [busyId, setBusyId] = useState<string | null>(null);
  const [showCancelled, setShowCancelled] = useState(false);

  const visible = sessions.filter(s => showCancelled || s.status !== "cancelled");
  const cancelledCount = sessions.filter(s => s.status === "cancelled").length;
  const connectedCount = agents.filter(
    a => a.mcpConnected && a.health !== "stale_path" && a.health !== "shadow_config",
  ).length;

  if (sessions.length === 0) return null;

  const handleCancel = async (session: ReviewSession) => {
    if (!bridge?.meshCancelReview) return;
    setBusyId(session.sessionId);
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
      setBusyId(null);
    }
  };

  const handleDelete = async (session: ReviewSession) => {
    if (!bridge?.meshDeleteReview) return;
    setBusyId(session.sessionId);
    try {
      const res = await bridge.meshDeleteReview(session.projectId, session.sessionId);
      if (res.ok) {
        toast.show("已移除审查记录");
        await onRefreshMesh();
      } else {
        toast.show("移除审查记录失败，请重试", { tone: "warn" });
      }
    } catch {
      toast.show("移除审查记录失败，请重试", { tone: "warn" });
    } finally {
      setBusyId(null);
    }
  };

  return (
    <HairlineSection
      title="Agent 专项审查"
      count={visible.length}
      meta={connectedCount > 0 ? `已连 ${connectedCount} 个 Agent` : "未连接 Agent"}
      action={
        cancelledCount > 0 ? (
          <Button
            variant="ghost"
            size="compact"
            onClick={() => setShowCancelled(v => !v)}
          >
            {showCancelled ? "隐藏已取消" : `显示已取消 (${cancelledCount})`}
          </Button>
        ) : undefined
      }
    >
      {visible.length === 0 ? (
        <p className="py-2 text-micro text-muted-foreground">{"当前没有活跃的审查单。"}</p>
      ) : (
        visible.map(session => {
          const st = STATUS_META[session.status] ?? STATUS_META.waiting_for_agent;
          const cancellable = isCancellableReview(session.status);
          const isBusy = busyId === session.sessionId;
          const verdictLabel =
            session.signoff?.verdict === "go"
              ? "通过"
              : session.signoff?.verdict === "conditional_go"
                ? "有条件通过"
                : session.signoff?.verdict === "no_go"
                  ? "未通过"
                  : null;

          return (
            <HairlineRow
              key={session.sessionId}
              muted={session.status === "cancelled"}
              leading={
                session.status === "signed_off" ? (
                  <IconShieldCheck size={14} aria-hidden="true" />
                ) : (
                  <IconSparkles size={14} aria-hidden="true" />
                )
              }
              title={
                <span className="inline-flex flex-wrap items-center gap-2">
                  <span>{session.title}</span>
                  <span className="kit-status-tag" data-tone={st.tone}>
                    {st.label}
                  </span>
                  {verdictLabel ? (
                    <span className="kit-status-tag" data-tone={session.signoff?.verdict === "no_go" ? "error" : "ok"}>
                      {verdictLabel}
                    </span>
                  ) : null}
                  {session.stale ? <span className="kit-status-tag" data-tone="warn">{"代码已变"}</span> : null}
                </span>
              }
              subtitle={
                session.status === "waiting_for_agent" || session.status === "open"
                  ? "等待你在外部 Agent 中粘贴指令并开始，未开始前不会占用资源"
                  : session.escalationReason
                    ? session.escalationReason
                    : session.signoff?.summary ?? undefined
              }
              meta={
                <>
                  <span>{`第 ${session.currentRound}/${session.maxRounds} 轮`}</span>
                  {session.counts.p0 + session.counts.p1 + session.counts.p2 > 0 ? (
                    <span>{`严重 ${session.counts.p0 + session.counts.p1} · 建议 ${session.counts.p2}`}</span>
                  ) : null}
                  <span>{formatRunWhen(session.updatedAt)}</span>
                </>
              }
              trailing={
                <>
                  {cancellable ? (
                    <Button
                      variant="ghost"
                      size="compact"
                      leadingIcon={IconCopy}
                      onClick={() => void copyPlainText(buildReviewHandoffPrompt(session), "已复制交接指令")}
                    >
                      {"复制指令"}
                    </Button>
                  ) : null}
                  <Button
                    variant="secondary"
                    size="compact"
                    leadingIcon={IconEye}
                    onClick={() => onInspectSession(session)}
                  >
                    {"详情"}
                  </Button>
                  {cancellable ? (
                    <InlineConfirmAction
                      label="取消"
                      confirmLabel="确认取消"
                      busy={isBusy}
                      onConfirm={() => handleCancel(session)}
                    />
                  ) : (
                    <InlineConfirmAction
                      label="移除"
                      confirmLabel="确认移除"
                      busy={isBusy}
                      onConfirm={() => handleDelete(session)}
                    />
                  )}
                </>
              }
            />
          );
        })
      )}
    </HairlineSection>
  );
}

export const REVIEW_PROFILE_MENU: { profile: ReviewProfile; label: string }[] = [
  { profile: "frontend", label: "前端界面与动效审查" },
  { profile: "backend", label: "后端与接口审查" },
  { profile: "release", label: "发版全量终审" },
  { profile: "fast", label: "当前改动快速审查" },
];
