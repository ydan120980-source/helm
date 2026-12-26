import { useState } from "react";
import {
  IconAdjustmentsHorizontal,
  IconAlertCircle,
  IconAlertTriangle,
  IconArrowRight,
  IconCheck,
  IconClock,
  IconEyeOff,
  IconFileCheck,
  IconFileDiff,
  IconFileText,
  IconGitBranch,
  IconLock,
  IconPlayerPlay,
  IconPlus,
  IconRestore,
  IconShieldCheck,
  IconTerminal2,
  IconTool,
  IconTrash,
} from "@tabler/icons-react";
import {
  AgentMark,
  Button,
  CheckMark,
  Collapse,
  Disclosure,
  EmptyState,
  IconButton,
  OpenWithMenu,
  TreeChevron,
} from "@ui/kit";
import {
  CONTRACT_STAGE_LABELS,
  type CheckRunResult,
  type CustomCheckRule,
  type EvidenceLedgerEntry,
  type FileProvenanceEntry,
  type FileProvenanceHit,
  type GateTier,
  type ProjectCollaborationState,
  type ProjectGovernanceState,
  type ProtectedViolation,
  type ToolDoctorEntry,
} from "@ui/data";
import {
  HUMAN_VIOLATION_LABELS,
  cleanCheckSummary,
  cleanPlainText,
  extractInstallHint,
  formatClockTime,
  getCheckDisplay,
  hasBuiltinVisualAudit,
  isEnvBlockedCheck,
  summarizeHookStatus,
  type GovernanceTone,
} from "./governance-copy";
import type { GovernanceDrawerTarget } from "./governance-detail-sheet";
import { CopyActionButton, formatDurationMs } from "./governance-panels";
import {
  buildGovernanceCheckHandoff,
  buildGovernanceContractBriefHandoff,
  buildGovernanceDiagnosticHandoff,
  buildGovernanceRunHandoff,
  buildGovernanceSetupGapHandoff,
  buildGovernanceToolGapHandoff,
  type ProjectHandoffContext,
} from "./agent-handoff";
import { AgentHandoffButton, AgentHandoffIconButton } from "./agent-handoff-ui";

function tonePill(tone: GovernanceTone): string {
  switch (tone) {
    case "ok":
      return "pj-pill-ok";
    case "warn":
      return "pj-pill-warn";
    case "error":
      return "pj-pill-error";
    case "running":
      return "pj-pill-head";
    case "neutral":
    default:
      return "pj-pill-neutral";
  }
}

function ProvenanceInlineRow({
  filePath,
  trace,
  traceLoading,
  onJumpSessionHit,
  jumpAttr,
}: {
  filePath?: string | null;
  trace: FileProvenanceEntry | null;
  traceLoading?: boolean;
  onJumpSessionHit?: (hit: FileProvenanceHit) => void;
  jumpAttr?: string;
}) {
  const hit = trace?.hits?.[0] ?? null;
  if (hit && onJumpSessionHit) {
    return (
      <div className="mt-1.5 flex flex-wrap items-center gap-2">
        <button
          type="button"
          className="pj-gov-prov-chip"
          data-gov-prov-jump={jumpAttr ?? undefined}
          onClick={() => onJumpSessionHit(hit)}
          title={hit.promptSnippet ? `该轮指令：${hit.promptSnippet}` : "跳转到关联会话步骤"}
        >
          <AgentMark agent={hit.agent} variant="icon" size={12} />
          <span className="truncate">
            {`来源：${hit.sessionTitle || hit.sessionId} · 第 ${hit.turnNumber} 轮 · ${hit.toolName}${hit.at ? ` · ${formatClockTime(hit.at)}` : ""}`}
          </span>
          <IconArrowRight size={11} aria-hidden="true" />
        </button>
        {hit.promptSnippet ? (
          <span className="min-w-0 truncate text-micro text-muted-foreground" title={hit.promptSnippet}>
            {`「${hit.promptSnippet}」`}
          </span>
        ) : null}
      </div>
    );
  }
  if (filePath && trace) {
    return (
      <span className="mt-1 inline-block text-micro text-muted-foreground">
        {"未匹配近期 Agent 编辑记录（可能为手动修改）"}
      </span>
    );
  }
  if (filePath && traceLoading) {
    return (
      <span className="mt-1 inline-block text-micro text-muted-foreground">
        {"正在查找关联会话…"}
      </span>
    );
  }
  return null;
}

function renderCheckDiagnostics(
  check: CheckRunResult,
  handoffCtx: ProjectHandoffContext,
  onOpenFile: (appId: string, relPath: string, line?: number | null) => void,
  traceByPath?: Record<string, FileProvenanceEntry>,
  traceLoading?: boolean,
  onJumpSessionHit?: (hit: FileProvenanceHit) => void,
) {
  if (!check.diagnostics.length) return null;
  return (
    <div className="pj-gov-diags">
      {check.diagnostics.slice(0, 15).map((d, idx) => {
        const trace = d.file && traceByPath ? (traceByPath[d.file] ?? null) : null;
        return (
          <div key={`${check.id}:${idx}`} className="pj-gov-diag-row">
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                {d.file ? (
                  <code className="font-mono text-micro font-medium text-foreground">
                    {d.line ? `${d.file}:${d.line}` : d.file}
                  </code>
                ) : null}
                {d.ruleId ? (
                  <span className="pj-pill pj-pill-neutral font-mono" title={d.ruleId}>{d.ruleId}</span>
                ) : null}
              </div>
              <p className="mt-0.5 text-micro text-muted-foreground">{d.message}</p>
              <ProvenanceInlineRow
                filePath={d.file}
                trace={trace}
                traceLoading={traceLoading}
                onJumpSessionHit={onJumpSessionHit}
              />
            </div>
            <div className="flex shrink-0 items-center gap-0.5">
              <AgentHandoffIconButton
                label={`复制单点问题交接单：${d.file ? (d.line ? `${d.file}:${d.line}` : d.file) : check.name}`}
                handoffTag={`gov-diag-${check.id}`}
                getPack={() => buildGovernanceDiagnosticHandoff(handoffCtx, check, d)}
              />
              {d.file ? (
                <OpenWithMenu
                  iconOnly
                  targetKind="file"
                  title={`在编辑器中打开 ${d.file}`}
                  onOpen={appId => onOpenFile(appId, d.file!, d.line)}
                />
              ) : null}
            </div>
          </div>
        );
      })}
      {check.truncated ? (
        <span className="mt-1.5 text-micro text-muted-foreground">
          {"问题较多，点击「详情与日志」查看完整内容。"}
        </span>
      ) : null}
    </div>
  );
}

export function GovernanceChecksView({
  state,
  handoffCtx,
  loading,
  error = null,
  running,
  isViewingHistory,
  inspectedRun,
  groupedChecks,
  doctorToolsById,
  expandedChecks,
  installMissingInRunCmd,
  traceByPath,
  traceLoading,
  rerunningCheckIds,
  approvingPaths,
  revokingApprovalIds,
  ignoringToolIds,
  resolvingReportIds,
  canRunSingleCheck,
  canApproveViolation,
  canIgnoreTool,
  onToggleCheckExpand,
  onRunTier,
  onRefresh,
  onRerunCheck,
  onOpenDrawer,
  onQuickApprove,
  onRevokeApproval,
  onToggleIgnoreTool,
  onJumpSessionHit,
  onOpenHooksSheet,
  onOpenFile,
  onResolveAgentReport,
}: {
  state: ProjectGovernanceState | null;
  handoffCtx: ProjectHandoffContext;
  loading: boolean;
  error?: string | null;
  running: boolean;
  isViewingHistory: boolean;
  inspectedRun: EvidenceLedgerEntry | null;
  groupedChecks: {
    issues: CheckRunResult[];
    passed: CheckRunResult[];
    missing: CheckRunResult[];
  };
  doctorToolsById: Map<string, ToolDoctorEntry>;
  expandedChecks: Set<string>;
  installMissingInRunCmd: string;
  traceByPath: Record<string, FileProvenanceEntry>;
  traceLoading: boolean;
  rerunningCheckIds: ReadonlySet<string>;
  approvingPaths: ReadonlySet<string>;
  revokingApprovalIds: ReadonlySet<string>;
  ignoringToolIds: ReadonlySet<string>;
  resolvingReportIds?: ReadonlySet<string>;
  canRunSingleCheck: boolean;
  canApproveViolation: boolean;
  canIgnoreTool: boolean;
  onToggleCheckExpand: (id: string) => void;
  onRunTier: (tier: GateTier) => void;
  onRefresh?: () => void;
  onRerunCheck: (checkId: string) => void;
  onOpenDrawer: (target: GovernanceDrawerTarget) => void;
  onQuickApprove: (violation: ProtectedViolation) => void;
  onRevokeApproval: (approvalId: string, path: string) => void;
  onToggleIgnoreTool: (toolId: string, ignored: boolean) => void;
  onJumpSessionHit: (hit: FileProvenanceHit) => void;
  onOpenHooksSheet: () => void;
  onOpenFile: (appId: string, relPath: string, line?: number | null) => void;
  onResolveAgentReport?: (reportId: string, resolved: boolean) => void;
}) {
  const [approvedOpen, setApprovedOpen] = useState(false);

  if (loading && !state) {
    return <EmptyState message="正在读取检查状态…" />;
  }
  if (error && !state) {
    return (
      <EmptyState
        message={`加载失败：${error}`}
        action={
          onRefresh ? (
            <Button variant="secondary" size="compact" onClick={onRefresh}>
              {"重试"}
            </Button>
          ) : undefined
        }
      />
    );
  }

  const liveViolations = !isViewingHistory ? (state?.liveViolations ?? []) : [];
  const approvedViolations = !isViewingHistory ? (state?.approvedViolations ?? []) : [];
  const staleByPath = new Map((state?.staleApprovals ?? []).map(s => [s.path, s]));
  const ignoredSet = new Set(state?.ignoredTools ?? []);
  const hooksNeedUpgrade =
    Boolean(state?.hooks) &&
    state!.hooks.state === "synced" &&
    state!.hooks.supportsHashApproval === false;

  const renderViolationRows = (violations: ProtectedViolation[]) => (
    <div className="pj-gov-diags" data-gov-violation-list>
      {violations.map(v => {
        const trace = traceByPath[v.path] ?? null;
        const stale = staleByPath.get(v.path) ?? null;
        const mtime = v.modifiedAt ?? trace?.modifiedAt ?? null;
        const isApproving = approvingPaths.has(v.path);
        return (
          <div key={`${v.reason}:${v.path}`} className="pj-gov-violation-row" data-gov-violation-row={v.path}>
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  className="pj-gov-file-link font-mono text-caption font-semibold text-foreground"
                  onClick={() =>
                    onOpenDrawer({
                      kind: "violation",
                      path: v.path,
                      reason: v.reason,
                      source: v.source,
                      matchedRule: v.matchedRule,
                      contentSha256: v.contentSha256,
                      modifiedAt: mtime,
                      added: v.added,
                      removed: v.removed,
                    })
                  }
                >
                  {v.path}
                </button>
                <span className="pj-pill pj-pill-error">{HUMAN_VIOLATION_LABELS[v.reason] ?? v.reason}</span>
                {v.matchedRule ? (
                  <span className="pj-pill pj-pill-neutral font-mono" title={`命中规则：${v.matchedRule}`}>
                    {`规则 ${v.matchedRule}`}
                  </span>
                ) : null}
                {stale ? (
                  <span className="pj-pill pj-pill-warn">{"上次批准已随新改动失效"}</span>
                ) : null}
              </div>

              <div className="mt-1 flex flex-wrap items-center gap-x-2.5 gap-y-1 text-micro text-muted-foreground tabular-nums">
                <span>{v.source === "staged" ? "已暂存" : v.source === "untracked" ? "未跟踪新文件" : "未暂存修改"}</span>
                {mtime ? (
                  <span className="inline-flex items-center gap-1">
                    <IconClock size={11} aria-hidden="true" />
                    <span>{formatClockTime(mtime)}</span>
                  </span>
                ) : null}
                {(v.added || v.removed) ? (
                  <span className="inline-flex items-center gap-1 font-mono">
                    {v.added ? <span className="pj-diff-add">{`+${v.added}`}</span> : null}
                    {v.removed ? <span className="pj-diff-del">{`-${v.removed}`}</span> : null}
                  </span>
                ) : null}
              </div>

              <ProvenanceInlineRow
                filePath={v.path}
                trace={trace}
                traceLoading={traceLoading}
                onJumpSessionHit={onJumpSessionHit}
                jumpAttr={v.path}
              />
            </div>

            <div className="flex shrink-0 flex-wrap items-center gap-1.5">
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconFileDiff}
                onClick={() =>
                  onOpenDrawer({
                    kind: "violation",
                    path: v.path,
                    reason: v.reason,
                    source: v.source,
                    matchedRule: v.matchedRule,
                    contentSha256: v.contentSha256,
                    modifiedAt: mtime,
                    added: v.added,
                    removed: v.removed,
                  })
                }
              >
                {"查看 Diff 与处置"}
              </Button>
              {canApproveViolation ? (
                <Button
                  variant="ghost"
                  size="compact"
                  leadingIcon={IconCheck}
                  loading={isApproving}
                  onClick={() => onQuickApprove(v)}
                >
                  {"批准放行"}
                </Button>
              ) : null}
            </div>
          </div>
        );
      })}
    </div>
  );

  const renderApprovedStrip = () => {
    if (!approvedViolations.length) return null;
    return (
      <div className="pj-gov-approved-strip px-3 py-1" data-gov-approved-strip>
        <Disclosure
          flush
          open={approvedOpen}
          onOpenChange={setApprovedOpen}
          summary={
            <span className="flex min-w-0 items-center gap-2">
              <IconShieldCheck size={15} className="shrink-0 pj-tone-ok" aria-hidden="true" />
              <span className="text-caption font-semibold text-foreground">
                {`已人工批准放行 (${approvedViolations.length})`}
              </span>
              <span className="truncate text-micro text-muted-foreground">
                {"仅放行当前内容；文件再次改动时会自动恢复拦截"}
              </span>
            </span>
          }
        >
          <div className="flex flex-col gap-1.5 pb-2">
            {hooksNeedUpgrade ? (
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-surface-1 px-2.5 py-2 text-micro">
                <span className="pj-tone-warn">
                  {"当前 Git Hooks 为旧版本，升级后命令行提交也能识别单文件放行。"}
                </span>
                <Button variant="secondary" size="compact" leadingIcon={IconGitBranch} onClick={onOpenHooksSheet}>
                  {"升级 Hooks"}
                </Button>
              </div>
            ) : null}
            {approvedViolations.map(item => (
              <div key={item.approval.id} className="pj-gov-approved-row" data-gov-approved-row={item.path}>
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <code className="font-mono text-caption font-medium text-foreground">{item.path}</code>
                    <span className="text-micro text-muted-foreground tabular-nums">
                      {formatClockTime(item.approval.approvedAt)}
                    </span>
                  </div>
                  <p className="mt-0.5 text-micro text-muted-foreground">{item.approval.note}</p>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <Button
                    variant="ghost"
                    size="compact"
                    onClick={() =>
                      onOpenDrawer({
                        kind: "violation",
                        path: item.path,
                        reason: item.reason,
                        source: item.source,
                        matchedRule: item.matchedRule,
                        contentSha256: item.approval.contentSha256,
                        modifiedAt: item.modifiedAt,
                        added: item.added,
                        removed: item.removed,
                      })
                    }
                  >
                    {"查看 Diff"}
                  </Button>
                  <Button
                    variant="secondary"
                    size="compact"
                    loading={revokingApprovalIds.has(item.approval.id)}
                    onClick={() => onRevokeApproval(item.approval.id, item.path)}
                  >
                    {"撤销批准"}
                  </Button>
                </div>
              </div>
            ))}
          </div>
        </Disclosure>
      </div>
    );
  };

  const openAgentReports = !isViewingHistory
    ? (state?.agentReports ?? []).filter(r => !r.resolved)
    : [];

  const renderAgentReportsSection = () => {
    if (openAgentReports.length === 0) return null;
    return (
      <div className="pj-gov-section" data-gov-agent-reports>
        <div className="pj-gov-section-head">
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <div className="flex items-center gap-2">
              <span className="pj-gov-legend-dot" data-kind="warn" aria-hidden="true" />
              <span className="text-caption font-semibold text-foreground">
                {`Agent 同步检查发现 (${openAgentReports.length})`}
              </span>
            </div>
            <span className="text-micro text-muted-foreground">
              {"外部 Agent 在深度审计中上报的检查结论，直接融入本项目检查流"}
            </span>
          </div>
        </div>
        <div className="flex flex-col">
          {openAgentReports.map(rep => {
            const busy = Boolean(resolvingReportIds?.has(rep.id));
            return (
              <div key={rep.id} className="pj-gov-issue-row-wrap" data-gov-agent-report={rep.id}>
                <div className="pj-gov-issue-row" data-tone={rep.status === "pass" ? "ok" : "warn"}>
                  <span className="pj-gov-row-icon" data-tone={rep.status === "pass" ? "ok" : "warn"} aria-hidden="true">
                    {rep.status === "pass" ? <IconCheck size={13} /> : <IconAlertTriangle size={13} />}
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-caption font-medium text-foreground">{rep.name}</span>
                      <span className="pj-pill pj-pill-neutral">{`来自 ${rep.sourceAgent}`}</span>
                      {rep.stale ? (
                        <span className="pj-pill pj-pill-warn">{"旧提交报告"}</span>
                      ) : null}
                    </div>
                    <p className="mt-0.5 text-micro text-muted-foreground">{rep.summary}</p>
                    {rep.suggestedAction ? (
                      <p className="mt-0.5 text-micro text-muted-foreground">{`建议：${rep.suggestedAction}`}</p>
                    ) : null}
                  </div>
                  {onResolveAgentReport ? (
                    <Button
                      variant="ghost"
                      size="compact"
                      loading={busy}
                      disabled={busy}
                      onClick={() => onResolveAgentReport(rep.id, true)}
                    >
                      {"标记已处理"}
                    </Button>
                  ) : null}
                </div>
              </div>
            );
          })}
        </div>
      </div>
    );
  };

  if (!inspectedRun) {
    const quickTools = (state?.doctor?.tools ?? []).filter(
      t => t.applicable && t.id !== "lefthook" && t.tier === "quick" && !ignoredSet.has(t.id),
    );
    const builtinPreviews = [
      { id: "protected-paths", title: "改动边界与受保护文件", category: "边界防线", purpose: "核对是否触碰受保护文件或超出任务范围" },
      { id: "builtin-cycle-scan", title: "模块循环依赖检查", category: "架构", purpose: "扫描 TS/JS 与 Rust 内部模块循环引用" },
      ...(hasBuiltinVisualAudit(state?.doctor)
        ? [{ id: "builtin-ui-visual-audit", title: "前端视觉与动效静态红线", category: "界面视觉", purpose: "扫描未命名容器查询、硬编码色值、超预算 !important 与动效红线" }]
        : []),
    ];

    return (
      <div className="flex flex-col gap-5 py-1" data-governance-empty>
        {renderAgentReportsSection()}

        {liveViolations.length > 0 ? (
          <div className="pj-gov-section">
            <div className="pj-gov-section-head">
              <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                <div className="flex items-center gap-2">
                  <span className="pj-gov-legend-dot" data-kind="fail" aria-hidden="true" />
                  <span className="text-caption font-semibold text-foreground">
                    {`实时越界与受保护改动 (${liveViolations.length})`}
                  </span>
                </div>
                <span className="text-micro text-muted-foreground">
                  {"点击文件查看 Diff、来源会话，并决定还原或放行"}
                </span>
              </div>
            </div>
            <div className="pj-gov-issue-card">
              {renderViolationRows(liveViolations)}
            </div>
          </div>
        ) : null}

        {renderApprovedStrip()}

        <div className="pj-gov-steps">
          <div className="pj-gov-step">
            <span className="pj-gov-step-num">{"1"}</span>
            <div className="flex flex-col gap-0.5">
              <strong className="text-caption font-semibold text-foreground">{"改前圈范围（可选）"}</strong>
              <span className="text-micro text-muted-foreground">
                {"限定本次允许改动的目录与验收项，防 AI 改偏"}
              </span>
            </div>
          </div>
          <div className="pj-gov-step">
            <span className="pj-gov-step-num">{"2"}</span>
            <div className="flex flex-col gap-0.5">
              <strong className="text-caption font-semibold text-foreground">{"改完跑快速自检"}</strong>
              <span className="text-micro text-muted-foreground">
                {"几秒核对受保护文件、循环依赖与代码规范"}
              </span>
            </div>
          </div>
          <div className="pj-gov-step">
            <span className="pj-gov-step-num">{"3"}</span>
            <div className="flex flex-col gap-0.5">
              <strong className="text-caption font-semibold text-foreground">{"问题与缺口一键交接"}</strong>
              <span className="text-micro text-muted-foreground">
                {"客观汇总报错定位、工具缺口与边界，交给 Agent 自主排查"}
              </span>
            </div>
          </div>
        </div>

        <div className="pj-gov-section">
          <div className="pj-gov-section-head">
            <div className="flex flex-col gap-0.5">
              <span className="text-caption font-semibold text-foreground">{"快速自检将包含的检查项"}</span>
              <span className="text-micro text-muted-foreground">
                {"不会修改仓库内任何业务代码；未装工具项将自动跳过且不计为通过。"}
              </span>
            </div>
            <div className="flex shrink-0 flex-wrap items-center gap-1.5">
              {quickTools.some(t => !t.installed) ? (
                <AgentHandoffButton
                  variant="ghost"
                  label="复制缺检报告"
                  copiedLabel="已复制"
                  withPreview
                  previewIconOnly
                  handoffTag="gov-preview-missing"
                  getPack={() => buildGovernanceToolGapHandoff(handoffCtx, quickTools.filter(t => !t.installed), "快速自检缺失工具")}
                />
              ) : null}
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconPlayerPlay}
                loading={running}
                onClick={() => onRunTier("quick")}
              >
                {"开始快速自检"}
              </Button>
            </div>
          </div>

          <div className="flex flex-col">
            {builtinPreviews.map(item => (
              <div key={item.id} className="pj-gov-missing-row">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="pj-status-dot" data-tone="ok" aria-hidden="true" />
                    <span className="text-caption font-medium text-foreground">{item.title}</span>
                    <span className="pj-pill pj-pill-neutral">{item.category}</span>
                  </div>
                  <p className="mt-0.5 text-micro text-muted-foreground">{item.purpose}</p>
                </div>
                <span className="pj-pill pj-pill-ok shrink-0">{"Helm 内置 · 就绪"}</span>
              </div>
            ))}
            {quickTools.map(tool => {
              const display = getCheckDisplay(tool.id, tool.name, tool.layer, tool.reason);
              return (
                <div key={tool.id} className="pj-gov-missing-row">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span
                        className="pj-status-dot"
                        data-tone={tool.installed ? "ok" : undefined}
                        aria-hidden="true"
                      />
                      <span className="text-caption font-medium text-foreground">{display.title}</span>
                      {display.toolTag ? (
                        <span className="font-mono text-micro text-muted-foreground">{display.toolTag}</span>
                      ) : null}
                      <span className="pj-pill pj-pill-neutral">{display.category}</span>
                    </div>
                    <p className="mt-0.5 text-micro text-muted-foreground">
                      {display.purpose || cleanPlainText(tool.reason)}
                    </p>
                  </div>
                  {tool.installed ? (
                    <span className="pj-pill pj-pill-ok shrink-0 tabular-nums" title={tool.resolvedPath ?? undefined}>
                      {tool.version ? `已就绪 · ${tool.version}` : "已就绪"}
                    </span>
                  ) : (
                    <div className="flex shrink-0 flex-wrap items-center gap-2">
                      <code className="pj-gov-cmd" title={tool.installHint}>{tool.installHint}</code>
                      <CopyActionButton
                        text={tool.installHint}
                        label="复制安装命令"
                        toastText={`已复制：${tool.installHint}`}
                        variant="secondary"
                      />
                      <AgentHandoffIconButton
                        label={`复制「${display.title}」工具缺失报告给 Agent`}
                        handoffTag={`gov-preview-tool-${tool.id}`}
                        getPack={() => buildGovernanceToolGapHandoff(handoffCtx, [tool])}
                      />
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      </div>
    );
  }

  const hasProtectedIssueInRun = groupedChecks.issues.some(c => c.id === "protected-paths");
  const showStandaloneLiveViolations = !isViewingHistory && liveViolations.length > 0 && !hasProtectedIssueInRun;
  const visibleMissingChecks = groupedChecks.missing.filter(c => !ignoredSet.has(c.id));
  const codeIssues = groupedChecks.issues.filter(c => !isEnvBlockedCheck(c));
  const envBlockedIssues = groupedChecks.issues.filter(isEnvBlockedCheck);
  const totalCodeIssueRows = codeIssues.length + (showStandaloneLiveViolations ? 1 : 0);

  return (
    <div className="flex flex-col gap-5">
      {/* Dual-track Track 2: Live Agent Check Reports fused natively into Check Details */}
      {renderAgentReportsSection()}
      {/* Group 1: Needs Attention (Real Code / Boundary Issues — frameless hairline rows matching Passed) */}
      {totalCodeIssueRows > 0 ? (
        <div className="pj-gov-section">
          <div className="pj-gov-section-head">
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <div className="flex items-center gap-2">
                <span className="pj-gov-legend-dot" data-kind="fail" aria-hidden="true" />
                <span className="text-caption font-semibold text-foreground">
                  {`需要处理 (${totalCodeIssueRows})`}
                </span>
              </div>
              <span className="text-micro text-muted-foreground">
                {"点击条目查看定位、原始日志与来源会话，或直接交给 Agent 处理"}
              </span>
            </div>
            <AgentHandoffButton
              variant="secondary"
              label="交给 Agent"
              copiedLabel="已复制"
              withPreview
              previewIconOnly
              handoffTag="gov-issues-all"
              getPack={() => buildGovernanceRunHandoff(handoffCtx, inspectedRun)}
            />
          </div>

          <div className="flex flex-col">
            {showStandaloneLiveViolations ? (
              <div className="pj-gov-issue-row-wrap" data-gov-issue-card="protected-paths-live">
                <div className="pj-gov-issue-row" data-tone="error">
                  <span className="pj-gov-row-icon" data-tone="error" aria-hidden="true">
                    <IconLock size={13} />
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-caption font-medium text-foreground">{"改动边界与受保护文件"}</span>
                      <span className="text-micro text-muted-foreground">{"实时工作区"}</span>
                    </div>
                    <p className="mt-0.5 text-micro text-muted-foreground">
                      {`检测到 ${liveViolations.length} 处受保护文件或任务范围改动，请核对后放行或还原`}
                    </p>
                  </div>
                </div>
                <div className="pj-gov-issue-sub">
                  {renderViolationRows(liveViolations)}
                </div>
              </div>
            ) : null}

            {codeIssues.map(check => {
              const tool = doctorToolsById.get(check.id);
              const display = getCheckDisplay(check.id, check.name, check.layer, tool?.reason);
              const isProtectedCard = check.id === "protected-paths" && !isViewingHistory && liveViolations.length > 0;
              const summaryLine = cleanCheckSummary(check, tool);
              const hasSubContent = isProtectedCard || check.diagnostics.length > 0;
              return (
                <div key={check.id} className="pj-gov-issue-row-wrap" data-gov-issue-card={check.id}>
                  <div className="pj-gov-issue-row" data-tone="error">
                    <span className="pj-gov-row-icon" data-tone="error" aria-hidden="true">
                      <IconAlertCircle size={13} />
                    </span>
                    <button
                      type="button"
                      className="min-w-0 flex-1 cursor-pointer border-0 bg-transparent p-0 text-left outline-none focus-visible:underline"
                      onClick={() => {
                        if (check.id !== "protected-paths") {
                          onOpenDrawer({ kind: "check", checkId: check.id });
                        }
                      }}
                    >
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-caption font-medium text-foreground" title={display.title}>
                          {display.title}
                        </span>
                        {display.toolTag ? (
                          <span className="font-mono text-micro text-muted-foreground">{display.toolTag}</span>
                        ) : null}
                        <span className="text-micro text-muted-foreground">{display.category}</span>
                      </div>
                      <p className="mt-0.5 truncate text-micro text-muted-foreground" title={summaryLine}>
                        {summaryLine}
                      </p>
                    </button>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                        {formatDurationMs(check.durationMs)}
                      </span>
                      {canRunSingleCheck && check.id !== "protected-paths" ? (
                        <IconButton
                          icon={IconPlayerPlay}
                          size="compact"
                          label={`重跑 ${display.title}`}
                          loading={rerunningCheckIds.has(check.id)}
                          onClick={() => onRerunCheck(check.id)}
                        />
                      ) : null}
                      {check.id !== "protected-paths" ? (
                        <Button
                          variant="ghost"
                          size="compact"
                          onClick={() => onOpenDrawer({ kind: "check", checkId: check.id })}
                        >
                          {"详情"}
                        </Button>
                      ) : null}
                      <AgentHandoffButton
                        variant="secondary"
                        label="交给 Agent"
                        copiedLabel="已复制"
                        withPreview
                        previewIconOnly
                        handoffTag={`gov-check-${check.id}`}
                        getPack={() => buildGovernanceCheckHandoff(handoffCtx, check, tool)}
                      />
                    </div>
                  </div>
                  {hasSubContent ? (
                    <div className="pj-gov-issue-sub">
                      {isProtectedCard
                        ? renderViolationRows(liveViolations)
                        : renderCheckDiagnostics(check, handoffCtx, onOpenFile, traceByPath, traceLoading, onJumpSessionHit)}
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        </div>
      ) : null}

      {/* Group 1.5: Host Environment Constraints (not code defects — never trips circuit breaker) */}
      {envBlockedIssues.length > 0 ? (
        <div className="pj-gov-section" data-gov-env-blocked-section>
          <div className="pj-gov-section-head">
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <div className="flex items-center gap-2">
                <span className="pj-status-dot" data-tone="warn" aria-hidden="true" />
                <span className="text-caption font-semibold text-foreground">
                  {`本机环境受限 (${envBlockedIssues.length})`}
                </span>
              </div>
              <span className="text-micro text-muted-foreground">
                {"由宿主机系统策略或本地环境导致，并非代码本身缺陷，不计入连续失败熔断"}
              </span>
            </div>
          </div>

          <div className="flex flex-col">
            {envBlockedIssues.map(check => {
              const tool = doctorToolsById.get(check.id);
              const display = getCheckDisplay(check.id, check.name, check.layer, tool?.reason);
              const summaryLine = cleanCheckSummary(check, tool);
              return (
                <div key={check.id} className="pj-gov-issue-row-wrap" data-gov-issue-card={check.id}>
                  <div className="pj-gov-issue-row" data-tone="warn">
                    <span className="pj-gov-row-icon" data-tone="warn" aria-hidden="true">
                      <IconAlertTriangle size={13} />
                    </span>
                    <button
                      type="button"
                      className="min-w-0 flex-1 cursor-pointer border-0 bg-transparent p-0 text-left outline-none focus-visible:underline"
                      onClick={() => onOpenDrawer({ kind: "check", checkId: check.id })}
                    >
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-caption font-medium text-foreground">{display.title}</span>
                        <span className="pj-pill pj-pill-warn">{"环境受限"}</span>
                      </div>
                      <p className="mt-0.5 truncate text-micro text-muted-foreground" title={summaryLine}>
                        {summaryLine}
                      </p>
                    </button>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                        {formatDurationMs(check.durationMs)}
                      </span>
                      {canRunSingleCheck ? (
                        <IconButton
                          icon={IconPlayerPlay}
                          size="compact"
                          label={`重跑 ${display.title}`}
                          loading={rerunningCheckIds.has(check.id)}
                          onClick={() => onRerunCheck(check.id)}
                        />
                      ) : null}
                      <Button
                        variant="ghost"
                        size="compact"
                        onClick={() => onOpenDrawer({ kind: "check", checkId: check.id })}
                      >
                        {"详情"}
                      </Button>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      ) : null}

      {/* Calm Collapsible Approved Violations Strip */}
      {renderApprovedStrip()}

      {/* Group 2: Passed Checks */}
      {groupedChecks.passed.length > 0 ? (
        <div className="pj-gov-section">
          <div className="pj-gov-section-head">
            <div className="flex items-center gap-2">
              <span className="pj-gov-legend-dot" data-kind="pass" aria-hidden="true" />
              <span className="text-caption font-semibold text-foreground">
                {`已通过 (${groupedChecks.passed.length})`}
              </span>
            </div>
          </div>

          <div className="flex flex-col">
            {groupedChecks.passed.map(check => {
              const tool = doctorToolsById.get(check.id);
              const display = getCheckDisplay(check.id, check.name, check.layer, tool?.reason);
              const isOpen = expandedChecks.has(check.id);
              return (
                <div key={check.id} className="pj-gov-row-wrap">
                  <button
                    type="button"
                    className="pj-gov-row"
                    aria-expanded={isOpen}
                    aria-controls={`gov-chk-${check.id}`}
                    onClick={() => onToggleCheckExpand(check.id)}
                  >
                    <span className="pj-gov-row-icon" data-tone="ok" aria-hidden="true">
                      <IconCheck size={13} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-caption font-medium text-foreground">{display.title}</span>
                        {display.toolTag ? (
                          <span className="font-mono text-micro text-muted-foreground">{display.toolTag}</span>
                        ) : null}
                        <span className="pj-pill pj-pill-neutral">{display.category}</span>
                      </div>
                      <p className="mt-0.5 truncate text-micro text-muted-foreground" title={cleanCheckSummary(check, tool)}>
                        {cleanCheckSummary(check, tool)}
                      </p>
                    </div>
                    <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                      {formatDurationMs(check.durationMs)}
                    </span>
                    <TreeChevron open={isOpen} />
                  </button>
                  <Collapse open={isOpen} id={`gov-chk-${check.id}`} aria-label={`${display.title} 执行详情`}>
                    <div className="pj-gov-row-detail">
                      <div className="flex flex-wrap items-center justify-between gap-2 text-micro text-muted-foreground">
                        <div className="flex flex-wrap items-center gap-3">
                          {display.purpose ? <span>{`检查目的：${display.purpose}`}</span> : null}
                          {check.exitCode !== null && check.exitCode !== undefined ? (
                            <span className="tabular-nums">{`退出码 ${check.exitCode}`}</span>
                          ) : null}
                        </div>
                        <div className="flex shrink-0 items-center gap-1.5">
                          {canRunSingleCheck ? (
                            <Button
                              variant="ghost"
                              size="compact"
                              leadingIcon={IconPlayerPlay}
                              loading={rerunningCheckIds.has(check.id)}
                              onClick={() => onRerunCheck(check.id)}
                            >
                              {"重跑"}
                            </Button>
                          ) : null}
                          <Button
                            variant="ghost"
                            size="compact"
                            leadingIcon={IconTerminal2}
                            onClick={() => onOpenDrawer({ kind: "check", checkId: check.id })}
                          >
                            {"原始输出"}
                          </Button>
                        </div>
                      </div>
                      {check.commandPreview ? (
                        <code
                          className="block truncate rounded-lg bg-surface-1 px-2.5 py-1.5 font-mono text-micro text-muted-foreground"
                          title={check.commandPreview}
                        >
                          {check.commandPreview}
                        </code>
                      ) : null}
                      {renderCheckDiagnostics(check, handoffCtx, onOpenFile, traceByPath, traceLoading, onJumpSessionHit)}
                    </div>
                  </Collapse>
                </div>
              );
            })}
          </div>
        </div>
      ) : null}

      {/* Group 3: Missing Tools (Honest NotRun + Direct Install Copy + Per-Project Ignore) */}
      {visibleMissingChecks.length > 0 ? (
        <div className="pj-gov-section">
          <div className="pj-gov-section-head">
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <div className="flex items-center gap-2">
                <span className="pj-gov-legend-dot" data-kind="missing" aria-hidden="true" />
                <span className="text-caption font-semibold text-foreground">
                  {`未安装工具 · 暂未覆盖 (${visibleMissingChecks.length})`}
                </span>
              </div>
              <span className="text-micro text-muted-foreground">
                {"不代表代码有错，也不会计为通过；装完点「刷新状态」生效，或对不需要的工具点「本项目忽略」"}
              </span>
            </div>
            <div className="flex shrink-0 flex-wrap items-center gap-1.5">
              <AgentHandoffButton
                variant="secondary"
                label="复制缺检报告"
                copiedLabel="已复制"
                withPreview
                previewIconOnly
                handoffTag="gov-run-missing-all"
                getPack={() => {
                  const tools = visibleMissingChecks
                    .map(c => doctorToolsById.get(c.id))
                    .filter((t): t is ToolDoctorEntry => Boolean(t));
                  return tools.length
                    ? buildGovernanceToolGapHandoff(handoffCtx, tools, "本次未覆盖检测工具")
                    : buildGovernanceRunHandoff(handoffCtx, inspectedRun);
                }}
              />
              {visibleMissingChecks.length >= 2 && installMissingInRunCmd ? (
                <CopyActionButton
                  text={installMissingInRunCmd}
                  label="复制全部安装命令"
                  copiedLabel="已复制全部"
                  variant="secondary"
                />
              ) : null}
            </div>
          </div>

          <div className="flex flex-col">
            {visibleMissingChecks.map(check => {
              const tool = doctorToolsById.get(check.id);
              const display = getCheckDisplay(check.id, check.name, check.layer, tool?.reason);
              const installHint = extractInstallHint(check, tool);
              return (
                <div key={check.id} className="pj-gov-missing-row">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-caption font-medium text-foreground">{display.title}</span>
                      {display.toolTag ? (
                        <span className="font-mono text-micro text-muted-foreground">{display.toolTag}</span>
                      ) : null}
                      <span className="pj-pill pj-pill-neutral">{display.category}</span>
                    </div>
                    <p className="mt-0.5 text-micro text-muted-foreground">
                      {display.purpose || cleanCheckSummary(check, tool)}
                    </p>
                  </div>
                  <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                    {installHint ? (
                      <>
                        <code className="pj-gov-cmd" title={installHint}>{installHint}</code>
                        <CopyActionButton
                          text={installHint}
                          label="复制安装命令"
                          toastText={`已复制：${installHint}`}
                          variant="secondary"
                        />
                      </>
                    ) : (
                      <span className="pj-pill pj-pill-neutral shrink-0">{"未安装"}</span>
                    )}
                    {canIgnoreTool ? (
                      <Button
                        variant="ghost"
                        size="compact"
                        leadingIcon={IconEyeOff}
                        loading={ignoringToolIds.has(check.id)}
                        onClick={() => onToggleIgnoreTool(check.id, true)}
                      >
                        {"本项目忽略"}
                      </Button>
                    ) : null}
                    <AgentHandoffIconButton
                      label={`复制「${display.title}」工具缺失报告给 Agent`}
                      handoffTag={`gov-run-missing-${check.id}`}
                      getPack={() =>
                        tool
                          ? buildGovernanceToolGapHandoff(handoffCtx, [tool])
                          : buildGovernanceCheckHandoff(handoffCtx, check, null)
                      }
                    />
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      ) : null}
    </div>
  );
}

export function GovernanceRulesView({
  state,
  collaboration = null,
  handoffCtx,
  canSyncHooks,
  canSaveBudget,
  clearingContract,
  onOpenContractSheet,
  onClearContract,
  onToggleAcceptance,
  onOpenPolicySheet,
  onOpenHooksSheet,
  onOpenBudgetSheet,
}: {
  state: ProjectGovernanceState | null;
  collaboration?: ProjectCollaborationState | null;
  handoffCtx: ProjectHandoffContext;
  canSyncHooks: boolean;
  canSaveBudget: boolean;
  clearingContract: boolean;
  onOpenContractSheet: () => void;
  onClearContract: () => void;
  onToggleAcceptance: (criterionId: string) => void;
  onOpenPolicySheet: () => void;
  onOpenHooksSheet: () => void;
  onOpenBudgetSheet: () => void;
}) {
  const contract = state?.contract ?? null;
  const policy = state?.policy ?? null;
  const hooks = state?.hooks ?? null;
  const budgetPolicy = state?.budgetPolicy ?? null;
  const breaker = state?.circuitBreaker ?? null;
  const hookSummary = summarizeHookStatus(hooks);

  return (
    <div className="flex flex-col gap-5" data-governance-contract>
      {/* 1. Task Scope */}
      <div className="pj-gov-section">
        <div className="pj-gov-section-head">
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="text-caption font-semibold text-foreground">{"本次任务范围与验收清单"}</span>
            <span className="text-micro text-muted-foreground">
              {"限定本轮允许改动的目录与验收项。"}
            </span>
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            {contract ? (
              <AgentHandoffButton
                variant="secondary"
                label="复制开工交接单"
                copiedLabel="已复制"
                withPreview
                previewIconOnly
                handoffTag="gov-contract-brief"
                getPack={() => buildGovernanceContractBriefHandoff(handoffCtx)}
              />
            ) : null}
            <Button variant="secondary" size="compact" onClick={onOpenContractSheet}>
              {contract ? "编辑范围" : "设定任务范围"}
            </Button>
            {contract ? (
              <Button
                variant="ghost"
                size="compact"
                leadingIcon={IconTrash}
                loading={clearingContract}
                onClick={onClearContract}
              >
                {"清除范围"}
              </Button>
            ) : null}
          </div>
        </div>

        {contract ? (
          <div className="flex flex-col gap-2.5 rounded-xl bg-surface-1 p-3.5">
            <div className="flex flex-wrap items-center gap-1.5">
              <strong className="text-body font-semibold text-foreground">{contract.title}</strong>
              <span className="pj-pill pj-pill-head">{CONTRACT_STAGE_LABELS[contract.stage]}</span>
              {contract.baseSha ? (
                <span className="pj-pill pj-pill-branch">
                  {"基于 "}
                  <code className="font-mono">{contract.baseSha.slice(0, 7)}</code>
                </span>
              ) : null}
            </div>
            <p className="text-caption text-muted-foreground">{contract.goal}</p>

            {contract.allowedPaths.length || contract.forbiddenPaths.length ? (
              <div className="flex flex-wrap gap-1.5">
                {contract.allowedPaths.map(p => (
                  <span
                    key={`allow:${p}`}
                    className="pj-gov-path-chip pj-pill-ok font-mono"
                    title={`允许修改：${p}`}
                  >
                    {`允许 ${p}`}
                  </span>
                ))}
                {contract.forbiddenPaths.map(p => (
                  <span
                    key={`deny:${p}`}
                    className="pj-gov-path-chip pj-pill-error font-mono"
                    title={`禁止修改：${p}`}
                  >
                    {`禁止 ${p}`}
                  </span>
                ))}
              </div>
            ) : null}

            {contract.acceptance.length ? (
              <div className="flex flex-col gap-1.5 border-t border-border/50 pt-2.5">
                <span className="text-micro font-medium text-muted-foreground">{"验收清单"}</span>
                {contract.acceptance.map(item => (
                  <div key={item.id} className="flex items-center gap-2 text-caption text-foreground">
                    <CheckMark
                      checked={item.checked}
                      onChange={() => onToggleAcceptance(item.id)}
                      label={`验收项：${item.text}`}
                    />
                    <span
                      className={
                        "cursor-pointer select-none " +
                        (item.checked ? "line-through text-muted-foreground" : "")
                      }
                      onClick={() => onToggleAcceptance(item.id)}
                    >
                      {item.text}
                    </span>
                  </div>
                ))}
              </div>
            ) : null}
          </div>
        ) : (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-surface-1 px-3.5 py-3">
            <span className="text-micro text-muted-foreground">
              {"尚未限定本轮任务范围。未设定时仍会自动守住下方的「受保护文件」，设定后可进一步拦截超范围修改。"}
            </span>
            <Button variant="secondary" size="compact" leadingIcon={IconPlus} onClick={onOpenContractSheet}>
              {"现在设定"}
            </Button>
          </div>
        )}

        {(() => {
          const otherContracts = (collaboration?.contracts ?? []).filter(
            c => c.worktreeId !== state?.worktreeId && c.contract.allowedPaths.length > 0,
          );
          if (!otherContracts.length) return null;
          return (
            <div className="flex flex-col gap-2 rounded-xl bg-surface-1 p-3" data-gov-sibling-scopes>
              <span className="text-micro font-medium text-muted-foreground">
                {`其他并行工作树已占目录（${otherContracts.length} 个工作树，编辑范围时避免重叠）`}
              </span>
              <div className="flex flex-col gap-1.5">
                {otherContracts.map(item => (
                  <div key={item.worktreeId} className="flex flex-wrap items-center gap-1.5 text-micro">
                    <span className="font-mono font-medium text-foreground">
                      {item.branch || item.worktreeName || item.worktreeId}
                    </span>
                    <span className="text-muted-foreground">{item.contract.title}</span>
                    {item.contract.allowedPaths.slice(0, 4).map(p => (
                      <code key={p} className="pj-pill pj-pill-neutral font-mono">{p}</code>
                    ))}
                  </div>
                ))}
              </div>
            </div>
          );
        })()}
      </div>

      {/* 2. Protected Paths */}
      <div className="pj-gov-section">
        <div className="pj-gov-section-head">
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <div className="flex items-center gap-2">
              <span className="text-caption font-semibold text-foreground">{"受保护文件（防 AI 绕过检查）"}</span>
              {policy ? (
                <span className={"pj-pill " + (policy.allowProtectedEdits ? "pj-pill-warn" : "pj-pill-ok")}>
                  {policy.allowProtectedEdits ? "已临时放行" : "严格拦截中"}
                </span>
              ) : null}
            </div>
            <span className="text-micro text-muted-foreground">
              {"改动这些受保护的规则或 CI 文件时会被自动拦截，防止外部 Agent 修改检查标准。"}
            </span>
          </div>
          <Button variant="secondary" size="compact" leadingIcon={IconLock} onClick={onOpenPolicySheet}>
            {"编辑保护清单"}
          </Button>
        </div>

        {policy?.protectedPaths.length ? (
          <div className="flex flex-wrap gap-1.5 rounded-xl bg-surface-1 p-3">
            {policy.protectedPaths.slice(0, 14).map(p => (
              <code key={p} className="pj-gov-path-chip pj-gov-path-chip-protected font-mono" title={p}>
                {p}
              </code>
            ))}
            {policy.protectedPaths.length > 14 ? (
              <span className="pj-gov-path-chip pj-gov-path-chip-protected">
                {`等共 ${policy.protectedPaths.length} 条`}
              </span>
            ) : null}
          </div>
        ) : (
          <span className="text-micro text-muted-foreground">{"暂无受保护路径。"}</span>
        )}
      </div>

      {/* 3. Cross-Terminal Git Hooks (Lefthook) */}
      <div className="pj-gov-section">
        <div className="pj-gov-section-head">
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <div className="flex items-center gap-2">
              <span className="text-caption font-semibold text-foreground">{"终端提交自动把关 (Git Hooks)"}</span>
              <span className={`pj-pill ${tonePill(hookSummary.tone)}`}>{hookSummary.label}</span>
            </div>
            <span className="text-micro text-muted-foreground">{hookSummary.detail}</span>
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            {hooks && hooks.state !== "synced" && hooks.state !== "not_git" ? (
              <AgentHandoffButton
                variant="ghost"
                label="复制缺口报告"
                copiedLabel="已复制"
                withPreview
                previewIconOnly
                handoffTag="gov-hooks-gap"
                getPack={() => buildGovernanceSetupGapHandoff(handoffCtx, "hooks")}
              />
            ) : null}
            {hooks && hooks.state !== "not_git" && canSyncHooks ? (
              <Button variant="secondary" size="compact" leadingIcon={IconGitBranch} onClick={onOpenHooksSheet}>
                {hooks.state === "synced" ? "查看 / 更新 Hooks" : "开启提交拦截"}
              </Button>
            ) : null}
          </div>
        </div>
      </div>

      {/* 4. Retry Circuit Breaker & Cost Guard */}
      {budgetPolicy && breaker ? (
        <div className="pj-gov-section">
          <div className="pj-gov-section-head">
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <div className="flex items-center gap-2">
                <span className="text-caption font-semibold text-foreground">{"异常与费用提醒"}</span>
                <span className={"pj-pill " + (budgetPolicy.enabled ? "pj-pill-ok" : "pj-pill-neutral")}>
                  {budgetPolicy.enabled ? "已开启" : "已关闭"}
                </span>
              </div>
              <span className="text-micro text-muted-foreground">
                {`连续失败 ${budgetPolicy.maxConsecutiveFailures} 次提醒暂停重试 · 单会话估算提醒线 $${budgetPolicy.maxSessionCostUsd} · 单日估算提醒线 $${budgetPolicy.maxDailyCostUsd}`}
              </span>
            </div>
            {canSaveBudget ? (
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconAdjustmentsHorizontal}
                onClick={onOpenBudgetSheet}
              >
                {"调整阈值"}
              </Button>
            ) : null}
          </div>
        </div>
      ) : null}
    </div>
  );
}

export function GovernanceToolsView({
  doctor,
  error = null,
  handoffCtx,
  toolsByGroup,
  ignoredTools,
  ignoringToolIds,
  trustedCustomRules = [],
  customRuleBusyId = null,
  canIgnoreTool,
  creatingReview,
  onRefresh,
  onToggleIgnoreTool,
  onRevokeCustomRule,
  onDeleteCustomRule,
  onInitReview,
  onOpenDoc,
  onOpenPolicySheet,
}: {
  doctor: ProjectGovernanceState["doctor"] | null;
  error?: string | null;
  handoffCtx: ProjectHandoffContext;
  toolsByGroup: { key: string; title: string; subtitle: string; items: ToolDoctorEntry[] }[];
  ignoredTools: string[];
  ignoringToolIds: ReadonlySet<string>;
  trustedCustomRules?: CustomCheckRule[];
  customRuleBusyId?: string | null;
  canIgnoreTool: boolean;
  creatingReview: boolean;
  onRefresh?: () => void;
  onToggleIgnoreTool: (toolId: string, ignored: boolean) => void;
  onRevokeCustomRule?: (ruleId: string) => void;
  onDeleteCustomRule?: (ruleId: string) => void;
  onInitReview: () => void;
  onOpenDoc: (relPath: string) => void;
  onOpenPolicySheet: () => void;
}) {
  const [ignoredOpen, setIgnoredOpen] = useState(false);
  const ignoredSet = new Set(ignoredTools);
  const ignoredEntries = (doctor?.tools ?? []).filter(t => t.applicable && ignoredSet.has(t.id));
  const activeGroups = toolsByGroup
    .map(g => ({ ...g, items: g.items.filter(t => !ignoredSet.has(t.id)) }))
    .filter(g => g.items.length > 0);

  return (
    <div className="flex flex-col gap-5" data-governance-doctor>
      {/* Collaboration & Review Docs */}
      <div className="pj-gov-section">
        <div className="pj-gov-section-head">
          <div className="flex flex-col gap-0.5">
            <span className="text-caption font-semibold text-foreground">{"仓库协作与评审规范"}</span>
            <span className="text-micro text-muted-foreground">
              {"Claude Code、Codex 与 GitHub Copilot 会优先读取仓库根目录的协作与评审规则。"}
            </span>
          </div>
        </div>

        <div className="pj-gov-docs-tray">
          <div className="pj-gov-docs-grid">
            <div className="pj-gov-doc-tile">
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-caption font-medium text-foreground">
                  <IconFileCheck size={14} className="text-muted-foreground" aria-hidden="true" />
                  <span>{"REVIEW.md"}</span>
                </span>
                <span className={"pj-pill " + (doctor?.docs.hasReviewMd ? "pj-pill-ok" : "pj-pill-neutral")}>
                  {doctor?.docs.hasReviewMd ? "已就绪" : "未创建"}
                </span>
              </div>
              <span className="text-micro text-muted-foreground">{"定义代码评审标准与发布红线"}</span>
              <div className="mt-auto flex flex-wrap items-center gap-1.5 pt-2">
                {doctor?.docs.hasReviewMd && doctor.docs.reviewMdPath ? (
                  <Button variant="secondary" size="compact" onClick={() => onOpenDoc(doctor.docs.reviewMdPath!)}>
                    {"打开阅读"}
                  </Button>
                ) : (
                  <>
                    <Button
                      variant="secondary"
                      size="compact"
                      leadingIcon={IconPlus}
                      loading={creatingReview}
                      onClick={onInitReview}
                    >
                      {"一键生成模板"}
                    </Button>
                    <AgentHandoffIconButton
                      label="复制 REVIEW.md 缺失报告给 Agent"
                      handoffTag="gov-setup-review"
                      getPack={() => buildGovernanceSetupGapHandoff(handoffCtx, "review")}
                    />
                  </>
                )}
              </div>
            </div>

            <div className="pj-gov-doc-tile">
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-caption font-medium text-foreground">
                  <IconFileText size={14} className="text-muted-foreground" aria-hidden="true" />
                  <span>{doctor?.docs.agentsMdPath ?? "AGENTS.md"}</span>
                </span>
                <span className={"pj-pill " + (doctor?.docs.hasAgentsMd ? "pj-pill-ok" : "pj-pill-neutral")}>
                  {doctor?.docs.hasAgentsMd ? "已就绪" : "未发现"}
                </span>
              </div>
              <span className="text-micro text-muted-foreground">{"声明项目工作规范与目录边界"}</span>
              <div className="mt-auto flex flex-wrap items-center gap-1.5 pt-2">
                {doctor?.docs.hasAgentsMd && doctor.docs.agentsMdPath ? (
                  <Button variant="secondary" size="compact" onClick={() => onOpenDoc(doctor.docs.agentsMdPath!)}>
                    {"打开阅读"}
                  </Button>
                ) : (
                  <AgentHandoffButton
                    variant="secondary"
                    label="复制缺口报告"
                    copiedLabel="已复制"
                    withPreview
                    previewIconOnly
                    handoffTag="gov-setup-agents"
                    getPack={() => buildGovernanceSetupGapHandoff(handoffCtx, "agents")}
                  />
                )}
              </div>
            </div>

            <div className="pj-gov-doc-tile">
              <div className="flex items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-caption font-medium text-foreground">
                  <IconLock size={14} className="text-muted-foreground" aria-hidden="true" />
                  <span>{".helm/policy.json"}</span>
                </span>
                <span className={"pj-pill " + (doctor?.docs.hasPolicyFile ? "pj-pill-ok" : "pj-pill-neutral")}>
                  {doctor?.docs.hasPolicyFile ? "自定义策略" : "内置默认"}
                </span>
              </div>
              <span className="text-micro text-muted-foreground">{"仓库级受保护路径清单（可随团队共享）"}</span>
              <div className="mt-auto pt-2">
                <Button variant="secondary" size="compact" onClick={onOpenPolicySheet}>
                  {"查看 / 编辑"}
                </Button>
              </div>
            </div>
          </div>
        </div>
      </div>

      {/* Tools Grouped Transparently by Tier + Separate Git Hook Group */}
      {activeGroups.length ? (
        activeGroups.map(group => (
          <div key={group.key} className="pj-gov-section">
            <div className="pj-gov-section-head">
              <div className="flex flex-wrap items-center gap-2">
                <IconTool size={14} className="text-muted-foreground" aria-hidden="true" />
                <span className="text-caption font-semibold text-foreground">{group.title}</span>
                <span className="text-micro text-muted-foreground">{group.subtitle}</span>
              </div>
            </div>

            <div className="flex flex-col">
              {group.items.map(tool => {
                const display = getCheckDisplay(tool.id, tool.name, tool.layer, tool.reason);
                return (
                  <div key={tool.id} className="pj-gov-missing-row">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span
                          className="pj-status-dot"
                          data-tone={tool.installed ? "ok" : undefined}
                          aria-hidden="true"
                        />
                        <span className="text-caption font-medium text-foreground">{display.title}</span>
                        {display.toolTag ? (
                          <span className="font-mono text-micro text-muted-foreground">{display.toolTag}</span>
                        ) : null}
                        <span className="pj-pill pj-pill-neutral">{display.category}</span>
                      </div>
                      <p className="mt-0.5 text-micro text-muted-foreground">
                        {display.purpose || cleanPlainText(tool.reason)}
                      </p>
                    </div>

                    {tool.installed ? (
                      <span
                        className="pj-pill pj-pill-ok shrink-0 tabular-nums"
                        title={tool.resolvedPath ?? undefined}
                      >
                        {tool.version ? `已就绪 · ${tool.version}` : "已就绪"}
                      </span>
                    ) : (
                      <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                        <code className="pj-gov-cmd" title={tool.installHint}>{tool.installHint}</code>
                        <CopyActionButton
                          text={tool.installHint}
                          label="复制安装命令"
                          toastText={`已复制：${tool.installHint}`}
                          variant="secondary"
                        />
                        {canIgnoreTool && tool.id !== "lefthook" ? (
                          <Button
                            variant="ghost"
                            size="compact"
                            leadingIcon={IconEyeOff}
                            loading={ignoringToolIds.has(tool.id)}
                            onClick={() => onToggleIgnoreTool(tool.id, true)}
                          >
                            {"本项目忽略"}
                          </Button>
                        ) : null}
                        <AgentHandoffIconButton
                          label={`复制「${display.title}」工具缺失报告给 Agent`}
                          handoffTag={`gov-tool-missing-${tool.id}`}
                          getPack={() => buildGovernanceToolGapHandoff(handoffCtx, [tool])}
                        />
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        ))
      ) : error && !doctor ? (
        <EmptyState
          message={`暂未能读取工具状态：${error}`}
          action={
            onRefresh ? (
              <Button variant="secondary" size="compact" onClick={onRefresh}>
                {"重试"}
              </Button>
            ) : undefined
          }
        />
      ) : (
        <EmptyState message="正在检测可用工具…" />
      )}

      {trustedCustomRules.length > 0 ? (
        <div className="pj-gov-section" data-gov-trusted-custom-rules>
          <div className="pj-gov-section-head">
            <div className="flex flex-col gap-0.5">
              <span className="text-caption font-semibold text-foreground">
                {`已批准自定义检查规则 (${trustedCustomRules.length})`}
              </span>
              <span className="text-micro text-muted-foreground">
                {"已信任并融入自动检查基底，命令改动时会自动撤销信任，也可在此随时停用或移除"}
              </span>
            </div>
          </div>
          <div className="flex flex-col">
            {trustedCustomRules.map(rule => {
              const busy = customRuleBusyId === rule.id;
              return (
                <div key={rule.id} className="pj-gov-approved-row" data-gov-trusted-rule={rule.id}>
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-caption font-medium text-foreground">{rule.name}</span>
                      <span className="pj-pill pj-pill-neutral">{`来自 ${rule.registeredBy}`}</span>
                      {rule.source === "repo_config" ? (
                        <span className="pj-pill pj-pill-neutral">{".helm/checks.json"}</span>
                      ) : null}
                    </div>
                    <code className="mt-0.5 block truncate font-mono text-micro text-muted-foreground" title={rule.command}>
                      {rule.command}
                    </code>
                    {rule.description ? (
                      <p className="mt-0.5 text-micro text-muted-foreground">{rule.description}</p>
                    ) : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {onRevokeCustomRule ? (
                      <Button
                        variant="secondary"
                        size="compact"
                        loading={busy}
                        disabled={busy}
                        onClick={() => onRevokeCustomRule(rule.id)}
                      >
                        {"撤销信任"}
                      </Button>
                    ) : null}
                    {onDeleteCustomRule && rule.source !== "repo_config" ? (
                      <Button
                        variant="ghost"
                        size="compact"
                        loading={busy}
                        disabled={busy}
                        onClick={() => onDeleteCustomRule(rule.id)}
                      >
                        {"移除"}
                      </Button>
                    ) : null}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      ) : null}

      {ignoredEntries.length > 0 ? (
        <div className="pj-gov-approved-strip px-3 py-1" data-gov-ignored-tools>
          <Disclosure
            flush
            open={ignoredOpen}
            onOpenChange={setIgnoredOpen}
            summary={
              <span className="flex min-w-0 items-center gap-2">
                <IconEyeOff size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                <span className="text-caption font-semibold text-foreground">
                  {`已忽略外部工具 (${ignoredEntries.length})`}
                </span>
                <span className="truncate text-micro text-muted-foreground">
                  {"已从本项目未装工具缺口中排除，绝不计为通过，可随时恢复"}
                </span>
              </span>
            }
          >
            <div className="flex flex-col gap-1.5 pb-2">
              {ignoredEntries.map(tool => {
                const display = getCheckDisplay(tool.id, tool.name, tool.layer, tool.reason);
                return (
                  <div key={tool.id} className="pj-gov-approved-row" data-gov-ignored-row={tool.id}>
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-caption font-medium text-foreground">{display.title}</span>
                        {display.toolTag ? (
                          <span className="font-mono text-micro text-muted-foreground">{display.toolTag}</span>
                        ) : null}
                      </div>
                      <p className="mt-0.5 text-micro text-muted-foreground">{display.purpose}</p>
                    </div>
                    <Button
                      variant="secondary"
                      size="compact"
                      leadingIcon={IconRestore}
                      loading={ignoringToolIds.has(tool.id)}
                      onClick={() => onToggleIgnoreTool(tool.id, false)}
                    >
                      {"恢复启用"}
                    </Button>
                  </div>
                );
              })}
            </div>
          </Disclosure>
        </div>
      ) : null}
    </div>
  );
}
