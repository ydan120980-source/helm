import { useMemo, useState } from "react";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconCheck,
  IconCopy,
  IconEye,
  IconPhoto,
  IconRefresh,
  IconShieldCheck,
  IconTerminal2,
  IconTrash,
} from "@tabler/icons-react";
import {
  AgentMark,
  Button,
  EmptyState,
  InlineConfirmAction,
  Segmented,
  Sheet,
} from "@ui/kit";
import type {
  FindingStatus,
  ReviewFinding,
  ReviewSession,
  ReviewSeverity,
} from "@ui/data";
import { copyPlainText, formatRunWhen } from "./governance-panels";

type SevFilter = "all" | "blocking" | "minor";

const STATUS_LABELS: Record<FindingStatus, string> = {
  open: "待修复",
  fixed_pending_verify: "待复验",
  verified_closed: "已闭环",
  reopened: "复发重开",
  disputed: "存在争议",
  wontfix: "不修复",
};

const VERDICT_META: Record<string, { label: string; cls: string }> = {
  go: { label: "审查通过", cls: "pj-pill-ok" },
  conditional_go: { label: "有条件通过", cls: "pj-pill-warn" },
  no_go: { label: "未通过", cls: "pj-pill-error" },
};

const DIMENSION_LABELS: Record<string, string> = {
  "ui-surface": "表面质感",
  "motion-spring": "物理动效",
  typography: "字体排版",
  "hover-clip": "悬停与裁切",
  logic: "逻辑边界",
  security: "安全脱敏",
  "artifact-hygiene": "编译产物",
  general: "综合",
};

function severityToneClass(sev: ReviewSeverity): string {
  if (sev === "P0" || sev === "P1") return "pj-pill-error";
  if (sev === "P2") return "pj-pill-warn";
  return "pj-pill-neutral";
}

function buildShortMcpDirective(session: ReviewSession): string {
  const playbookUri = `helm://playbooks/${session.playbookId}`;
  const visualExtra =
    session.profile === "frontend"
      ? "\n- 同时读取 `helm://visual/apple-motion-rubric` 与 `helm://visual/dom-audit.js` 在真实浏览器校验多视口、深浅色与悬停态。"
      : "";
  return (
    `请通过已连接的 Helm MCP 继续处理「${session.title}」（会话 \`${session.sessionId}\`，第 ${session.currentRound}/${session.maxRounds} 轮）：\n` +
    `- 先调用 \`helm_get_project_context(project_id="${session.projectId}")\` 与读取 \`${playbookUri}\` 获取任务边界与当前缺陷账本；${visualExtra}\n` +
    `- 修复后调用 \`helm_review_submit_receipt\`，独立只读复验后调用 \`helm_review_submit_ledger\` 与 \`helm_review_signoff\` 更新 Helm 代码检查。`
  );
}

export function ReviewDrawer({
  session,
  onClose,
  onAdvanceRound,
  onCancelSession,
  onDeleteSession,
  onLaunchTerminal,
  onOpenFile,
}: {
  session: ReviewSession | null;
  onClose: () => void;
  onAdvanceRound: (session: ReviewSession) => Promise<void>;
  onCancelSession?: (session: ReviewSession) => Promise<void>;
  onDeleteSession: (session: ReviewSession) => Promise<void>;
  onLaunchTerminal: (session: ReviewSession, agent: string) => Promise<void>;
  onOpenFile?: (projectId: string, worktreeId: string | null, appId: string, relPath: string, line?: number | null) => void;
}) {
  const [sevFilter, setSevFilter] = useState<SevFilter>("all");
  const [selectedRoundIdx, setSelectedRoundIdx] = useState<number | null>(null);
  const [advancing, setAdvancing] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [deleting, setDeleting] = useState(false);

  const rounds = session?.rounds ?? [];
  const activeRound = useMemo(() => {
    if (!rounds.length) return null;
    if (selectedRoundIdx !== null && rounds[selectedRoundIdx]) {
      return rounds[selectedRoundIdx];
    }
    return rounds[rounds.length - 1];
  }, [rounds, selectedRoundIdx]);

  const filteredFindings: ReviewFinding[] = useMemo(() => {
    const list = activeRound?.findings ?? [];
    if (sevFilter === "blocking") {
      return list.filter(f => f.severity === "P0" || f.severity === "P1" || f.isRegression);
    }
    if (sevFilter === "minor") {
      return list.filter(f => f.severity === "P2" || f.severity === "P3");
    }
    return list;
  }, [activeRound, sevFilter]);

  const verdictMeta = session?.signoff ? VERDICT_META[session.signoff.verdict] : null;

  return (
    <Sheet
      open={Boolean(session)}
      onOpenChange={open => {
        if (!open) {
          setSelectedRoundIdx(null);
          setSevFilter("all");
          onClose();
        }
      }}
      size="lg"
      scrollable
      title={session ? `${session.title} · 审查详情` : "审查详情"}
      description={
        session
          ? `${session.projectName}${session.branch ? ` / ${session.branch}` : ""} · 第 ${session.currentRound}/${session.maxRounds} 轮 · ${session.sessionId}`
          : undefined
      }
      footer={
        session ? (
          <div className="flex w-full flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              {onCancelSession &&
              session.status !== "cancelled" &&
              session.status !== "signed_off" ? (
                <InlineConfirmAction
                  label="取消审查"
                  confirmLabel="确认取消"
                  busy={cancelling}
                  onConfirm={async () => {
                    setCancelling(true);
                    try {
                      await onCancelSession(session);
                    } finally {
                      setCancelling(false);
                    }
                  }}
                />
              ) : null}
              <Button
                variant="ghost"
                size="compact"
                leadingIcon={IconTrash}
                loading={deleting}
                onClick={async () => {
                  setDeleting(true);
                  try {
                    await onDeleteSession(session);
                    onClose();
                  } finally {
                    setDeleting(false);
                  }
                }}
              >
                {"移除记录"}
              </Button>
              <Button
                variant="ghost"
                size="compact"
                leadingIcon={IconTerminal2}
                onClick={() => {
                  const candidate = (activeRound?.reviewerAgent ?? "").toLowerCase();
                  const preferred = ["claude", "codex", "opencode", "cursor", "gemini"].includes(candidate)
                    ? candidate
                    : "claude";
                  void onLaunchTerminal(session, preferred);
                }}
              >
                {"打开终端"}
              </Button>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              {session.currentRound < session.maxRounds &&
              session.status !== "signed_off" &&
              session.status !== "cancelled" ? (
                <Button
                  variant="secondary"
                  size="compact"
                  leadingIcon={IconRefresh}
                  loading={advancing}
                  onClick={async () => {
                    setAdvancing(true);
                    try {
                      await onAdvanceRound(session);
                    } finally {
                      setAdvancing(false);
                    }
                  }}
                >
                  {"下一轮复验"}
                </Button>
              ) : null}
              {session.status !== "cancelled" ? (
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={IconCopy}
                  onClick={() =>
                    void copyPlainText(
                      buildShortMcpDirective(session),
                      "已复制交接指令，粘贴给已连接的 Agent 即可继续",
                    )
                  }
                >
                  {"复制交接指令"}
                </Button>
              ) : null}
            </div>
          </div>
        ) : undefined
      }
    >
      {session ? (
        <div className="flex flex-col gap-5" data-review-drawer={session.sessionId}>
          {/* Status / Signoff / Stale Strip */}
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              {verdictMeta ? (
                <span className={`pj-pill ${verdictMeta.cls}`}>{verdictMeta.label}</span>
              ) : session.status === "cancelled" ? (
                <span className="pj-pill pj-pill-neutral">{"已取消"}</span>
              ) : session.status === "escalated" ? (
                <span className="pj-pill pj-pill-error">{"需你决定"}</span>
              ) : session.status === "awaiting_fix" ? (
                <span className="pj-pill pj-pill-warn">{"待修复"}</span>
              ) : session.status === "awaiting_reverify" ? (
                <span className="pj-pill pj-pill-head">{"待复验"}</span>
              ) : session.status === "in_progress" ? (
                <span className="pj-pill pj-pill-head">{"审查中"}</span>
              ) : (
                <span className="pj-pill pj-pill-neutral">{"待 Agent 接单"}</span>
              )}
              {session.stale ? (
                <span className="pj-pill pj-pill-warn">{"代码已变更 · 需复验"}</span>
              ) : null}
              <span className="text-micro text-muted-foreground tabular-nums">
                {`P0 ${session.counts.p0} · P1 ${session.counts.p1} · P2 ${session.counts.p2} · 已闭环 ${session.counts.verifiedClosed}`}
              </span>
            </div>

            {rounds.length > 1 ? (
              <Segmented
                size="compact"
                value={String(selectedRoundIdx ?? rounds.length - 1)}
                onChange={v => setSelectedRoundIdx(Number(v))}
                aria-label="切换审查轮次"
                items={rounds.map((r, idx) => ({
                  value: String(idx),
                  label: `第 ${r.round} 轮`,
                }))}
              />
            ) : null}
          </div>

          {session.escalationReason ? (
            <div className="pj-mesh-notice" data-tone="error">
              <IconAlertTriangle size={15} className="mt-0.5 shrink-0" aria-hidden="true" />
              <div className="min-w-0 flex-1 text-caption">{session.escalationReason}</div>
            </div>
          ) : null}

          {session.signoff ? (
            <div className="pj-mesh-notice" data-tone={session.signoff.verdict === "no_go" ? "error" : "ok"}>
              <IconShieldCheck size={15} className="mt-0.5 shrink-0" aria-hidden="true" />
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2 text-caption font-medium text-foreground">
                  <span>{session.signoff.summary || "已完成签核"}</span>
                  {session.signoff.signedBy ? (
                    <span className="text-micro text-muted-foreground">{`by ${session.signoff.signedBy}`}</span>
                  ) : null}
                  <span className="text-micro text-muted-foreground tabular-nums">
                    {formatRunWhen(session.signoff.signedAt)}
                  </span>
                </div>
              </div>
            </div>
          ) : null}

          {/* Non-Invasive DOM Audit Metrics (Frontend Visual Reviews) */}
          {activeRound && activeRound.domAudits.length > 0 ? (
            <div className="flex flex-col gap-2">
              <span className="text-caption font-semibold text-foreground">{"界面实测检查"}</span>
              <div className="flex flex-col gap-2">
                {activeRound.domAudits.map((m, idx) => {
                  const cells = [
                    { label: "横向溢出", val: m.docOverflowX, unit: "px" },
                    { label: "越屏元素", val: m.offscreenCount },
                    { label: "意外裁切", val: m.clippedCount },
                    { label: "布局过渡", val: m.layoutTransitionCount },
                    { label: "极小字", val: m.tinyTextCount },
                    { label: "小点击区", val: m.smallTargetCount },
                    { label: "重叠", val: m.overlapCount },
                    { label: "缺等宽数", val: m.nonTabularNumCount },
                  ];
                  return (
                    <div key={idx} className="pj-mesh-dom-strip">
                      <div className="flex items-center gap-2 text-micro text-muted-foreground">
                        <span className="font-medium text-foreground">{m.viewport || "桌面视口"}</span>
                        {m.theme ? <span>{m.theme === "dark" ? "深色" : "浅色"}</span> : null}
                      </div>
                      <div className="pj-mesh-dom-grid tabular-nums">
                        {cells.map(c => (
                          <div key={c.label} className="pj-mesh-dom-cell" data-bad={c.val > 0 ? "true" : undefined}>
                            <span className="text-micro text-muted-foreground">{c.label}</span>
                            <strong className="text-caption font-semibold">
                              {c.val}{c.unit ?? ""}
                            </strong>
                          </div>
                        ))}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : null}

          {/* Findings Filter + Hairline Fix Ledger */}
          <div className="flex flex-col gap-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="text-caption font-semibold text-foreground">
                  {`发现的问题 (${activeRound?.findings.length ?? 0})`}
                </span>
                {activeRound?.reviewerAgent ? (
                  <span className="inline-flex items-center gap-1 text-micro text-muted-foreground">
                    <AgentMark agent={activeRound.reviewerAgent} variant="icon" size={14} />
                    <span>{activeRound.reviewerAgent}</span>
                  </span>
                ) : null}
              </div>
              <Segmented
                size="compact"
                value={sevFilter}
                onChange={v => setSevFilter(v as SevFilter)}
                aria-label="筛选严重度"
                items={[
                  { value: "all", label: "全部" },
                  { value: "blocking", label: "阻塞 P0/P1" },
                  { value: "minor", label: "建议 P2/P3" },
                ]}
              />
            </div>

            {filteredFindings.length === 0 ? (
              <EmptyState
                message={
                  session.status === "cancelled"
                    ? "本次审查已取消。"
                    : activeRound?.submittedAt
                      ? "当前筛选条件下没有未处理的问题。"
                      : "已创建审查单。点击下方「复制交接指令」发给外部 Agent，完成后结果会自动显示在这里。"
                }
              />
            ) : (
              <div className="flex flex-col">
                {filteredFindings.map(f => {
                  const closed = f.status === "verified_closed" || f.status === "wontfix";
                  return (
                    <div key={f.id} className="pj-gov-issue-row-wrap" data-review-finding={f.id}>
                      <div className="pj-gov-issue-row" data-tone={closed ? "ok" : f.severity === "P0" || f.severity === "P1" ? "error" : "warn"}>
                        <span
                          className="pj-gov-row-icon"
                          data-tone={closed ? "ok" : f.severity === "P0" || f.severity === "P1" ? "error" : "warn"}
                          aria-hidden="true"
                        >
                          {closed ? <IconCheck size={13} /> : <IconAlertCircle size={13} />}
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className={`pj-pill ${severityToneClass(f.severity)}`}>{f.severity}</span>
                            <code className="font-mono text-micro text-muted-foreground">{f.id}</code>
                            <span className="text-caption font-medium text-foreground">{f.title}</span>
                            <span className="text-micro text-muted-foreground">
                              {DIMENSION_LABELS[f.dimension] ?? f.dimension}
                            </span>
                            {f.isRegression ? <span className="pj-pill pj-pill-error">{"回归"}</span> : null}
                            <span className="pj-pill pj-pill-neutral">{STATUS_LABELS[f.status]}</span>
                          </div>
                          {f.file ? (
                            <div className="mt-1 flex flex-wrap items-center gap-2 text-micro text-muted-foreground">
                              <button
                                type="button"
                                className="pj-gov-file-link font-mono text-micro text-foreground"
                                onClick={() => onOpenFile?.(session.projectId, session.worktreeId || null, "system", f.file!, f.line)}
                              >
                                {f.line ? `${f.file}:${f.line}` : f.file}
                              </button>
                              {f.viewport ? <span>{f.viewport}</span> : null}
                              {f.theme ? <span>{f.theme === "dark" ? "深色" : "浅色"}</span> : null}
                            </div>
                          ) : null}
                          <div className="mt-1 flex flex-col gap-0.5 text-micro text-muted-foreground">
                            {f.observed ? <span>{`实测：${f.observed}`}</span> : null}
                            {f.expected ? <span>{`预期：${f.expected}`}</span> : null}
                            {f.rootCauseFix ? <span className="text-foreground">{`根因修复：${f.rootCauseFix}`}</span> : null}
                            {f.siblingSweep ? <span>{`同类项清扫：${f.siblingSweep}`}</span> : null}
                            {f.disputeReason ? <span className="pj-tone-warn">{`争议说明：${f.disputeReason}`}</span> : null}
                          </div>
                          {f.screenshotPath ? (
                            <div className="mt-1 flex items-center gap-1.5 text-micro text-muted-foreground">
                              <IconPhoto size={12} aria-hidden="true" />
                              <code className="truncate font-mono">{f.screenshotPath}</code>
                            </div>
                          ) : null}
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>

          {/* Honest Coverage: Verified vs Unverified Scope */}
          {activeRound && (activeRound.verifiedScope.length > 0 || activeRound.unverifiedScope.length > 0) ? (
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="pj-mesh-scope-box">
                <span className="text-micro font-semibold text-foreground">
                  {`已实测覆盖 (${activeRound.verifiedScope.length})`}
                </span>
                {activeRound.verifiedScope.length > 0 ? (
                  <ul className="mt-1.5 flex flex-col gap-1 text-micro text-muted-foreground">
                    {activeRound.verifiedScope.map((item, i) => (
                      <li key={i} className="flex items-start gap-1.5">
                        <IconCheck size={12} className="mt-0.5 shrink-0 pj-tone-ok" aria-hidden="true" />
                        <span>{item}</span>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="mt-1 text-micro text-muted-foreground">{"暂无"}</p>
                )}
              </div>
              <div className="pj-mesh-scope-box">
                <span className="text-micro font-semibold text-foreground">
                  {`未验证范围 (${activeRound.unverifiedScope.length})`}
                </span>
                {activeRound.unverifiedScope.length > 0 ? (
                  <ul className="mt-1.5 flex flex-col gap-1 text-micro text-muted-foreground">
                    {activeRound.unverifiedScope.map((item, i) => (
                      <li key={i} className="flex items-start gap-1.5">
                        <IconEye size={12} className="mt-0.5 shrink-0 pj-tone-warn" aria-hidden="true" />
                        <span>{item}</span>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className="mt-1 text-micro text-muted-foreground">{"本次覆盖完整，无未验死角"}</p>
                )}
              </div>
            </div>
          ) : null}
        </div>
      ) : null}
    </Sheet>
  );
}
