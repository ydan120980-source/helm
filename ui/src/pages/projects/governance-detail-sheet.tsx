import { useEffect, useMemo, useRef, useState } from "react";
import {
  IconAlertTriangle,
  IconArrowBackUp,
  IconArrowRight,
  IconCheck,
  IconClock,
  IconFileDiff,
  IconFolder,
  IconGitBranch,
  IconHistory,
  IconPlayerPlay,
  IconShieldCheck,
  IconTerminal2,
} from "@tabler/icons-react";
import {
  AgentMark,
  Button,
  OpenWithMenu,
  SearchField,
  Sheet,
  SplitDiff,
  toast,
} from "@ui/kit";
import {
  GATE_STATUS_LABELS,
  getProjectBridge,
  governanceErrorMessage,
  statusPillClass,
  type ApprovedViolation,
  type CheckRunResult,
  type EvidenceLedgerEntry,
  type FileProvenanceEntry,
  type FileProvenanceHit,
  type GitFileDiff,
  type ProjectEntry,
  type ProjectGovernanceState,
  type ProtectedViolation,
  type StaleApprovalNotice,
  type ToolDoctorEntry,
  type ViolationReason,
} from "@ui/data";
import {
  HUMAN_VIOLATION_LABELS,
  cleanCheckSummary,
  formatClockTime,
  getCheckDisplay,
} from "./governance-copy";
import { CopyActionButton, formatDurationMs } from "./governance-panels";
import {
  buildGovernanceCheckHandoff,
  buildGovernanceDiagnosticHandoff,
  buildGovernanceViolationHandoff,
  type ProjectHandoffContext,
} from "./agent-handoff";
import { AgentHandoffButton, AgentHandoffIconButton } from "./agent-handoff-ui";

export type GovernanceDrawerTarget =
  | {
      kind: "violation";
      path: string;
      reason: ViolationReason;
      source: string;
      matchedRule?: string | null;
      contentSha256?: string | null;
      modifiedAt?: string | null;
      added?: number | null;
      removed?: number | null;
    }
  | {
      kind: "check";
      checkId: string;
    };

function sourceLabel(source: string): string {
  switch (source) {
    case "staged":
      return "已暂存";
    case "untracked":
      return "未跟踪新文件";
    case "unstaged":
    default:
      return "未暂存修改";
  }
}

export function GovernanceIssueDrawer({
  target,
  onClose,
  project,
  worktreeId,
  state,
  inspectedRun,
  doctorToolsById,
  handoffCtx,
  traceByPath,
  traceLoading,
  rerunningCheckIds,
  onStateChange,
  onGitChanged,
  onRerunCheck,
  onOpenFile,
  onOpenHooksSheet,
  onJumpSessionHit,
}: {
  target: GovernanceDrawerTarget | null;
  onClose: () => void;
  project: ProjectEntry;
  worktreeId: string | null;
  state: ProjectGovernanceState | null;
  inspectedRun: EvidenceLedgerEntry | null;
  doctorToolsById: Map<string, ToolDoctorEntry>;
  handoffCtx: ProjectHandoffContext;
  traceByPath: Record<string, FileProvenanceEntry>;
  traceLoading: boolean;
  rerunningCheckIds: ReadonlySet<string>;
  onStateChange: (next: ProjectGovernanceState) => void;
  onGitChanged?: () => void;
  onRerunCheck: (checkId: string) => Promise<void>;
  onOpenFile: (appId: string, relPath: string, line?: number | null) => void;
  onOpenHooksSheet: () => void;
  onJumpSessionHit: (hit: FileProvenanceHit) => void;
}) {
  const bridge = getProjectBridge();
  const [note, setNote] = useState("");
  const [approving, setApproving] = useState(false);
  const [revoking, setRevoking] = useState(false);
  const [confirmRevert, setConfirmRevert] = useState(false);
  const [reverting, setReverting] = useState(false);
  const [diff, setDiff] = useState<GitFileDiff | null>(null);
  const [diffLoading, setDiffLoading] = useState(false);
  const [diffError, setDiffError] = useState("");
  const [logQuery, setLogQuery] = useState("");
  const diffSeqRef = useRef(0);
  const lastTargetRef = useRef<GovernanceDrawerTarget | null>(null);
  if (target) {
    lastTargetRef.current = target;
  }
  const activeTarget = target ?? lastTargetRef.current;
  const isOpen = Boolean(target);

  const violationPath = activeTarget?.kind === "violation" ? activeTarget.path : null;
  const violationSource = activeTarget?.kind === "violation" ? activeTarget.source : null;

  useEffect(() => {
    if (!target) return;
    setNote("");
    setConfirmRevert(false);
    setLogQuery("");
    toast.dismiss();
  }, [target?.kind === "violation" ? target.path : null, target?.kind === "check" ? target.checkId : null]);

  // Load live Git Diff whenever viewing a violation file.
  useEffect(() => {
    if (!target || target.kind !== "violation" || !bridge?.gitDiff) {
      if (!activeTarget || activeTarget.kind !== "violation") {
        setDiff(null);
        setDiffLoading(false);
        setDiffError("");
      }
      return;
    }
    const seq = ++diffSeqRef.current;
    setDiffLoading(true);
    setDiffError("");
    void bridge
      .gitDiff(project.id, target.path, {
        worktreeId,
        staged: target.source === "staged",
      })
      .then(reply => {
        if (diffSeqRef.current !== seq) return;
        setDiffLoading(false);
        if (!reply.ok) {
          setDiff(null);
          setDiffError(reply.error);
          return;
        }
        setDiff(reply.diff);
      })
      .catch(() => {
        if (diffSeqRef.current === seq) {
          setDiffLoading(false);
          setDiffError("无法读取文件 Diff");
        }
      });
  }, [bridge, project.id, worktreeId, target, activeTarget?.kind, violationPath, violationSource, state?.dirtyFingerprint]);

  const liveViolation: ProtectedViolation | null = useMemo(() => {
    if (activeTarget?.kind !== "violation") return null;
    return (
      state?.liveViolations.find(v => v.path === activeTarget.path) ?? {
        path: activeTarget.path,
        reason: activeTarget.reason,
        source: activeTarget.source,
        matchedRule: activeTarget.matchedRule,
        contentSha256: activeTarget.contentSha256,
        modifiedAt: activeTarget.modifiedAt,
        added: activeTarget.added,
        removed: activeTarget.removed,
      }
    );
  }, [activeTarget, state?.liveViolations]);

  const approvedMatch: ApprovedViolation | null = useMemo(() => {
    if (activeTarget?.kind !== "violation") return null;
    return (state?.approvedViolations ?? []).find(a => a.path === activeTarget.path) ?? null;
  }, [activeTarget, state?.approvedViolations]);

  const staleMatch: StaleApprovalNotice | null = useMemo(() => {
    if (activeTarget?.kind !== "violation") return null;
    return (state?.staleApprovals ?? []).find(s => s.path === activeTarget.path) ?? null;
  }, [activeTarget, state?.staleApprovals]);

  const resolvedCheck: CheckRunResult | null = useMemo(() => {
    if (activeTarget?.kind !== "check") return null;
    const fromInspected = inspectedRun?.checks.find(c => c.id === activeTarget.checkId);
    if (fromInspected) return fromInspected;
    return state?.latestRun?.checks.find(c => c.id === activeTarget.checkId) ?? null;
  }, [activeTarget, inspectedRun, state?.latestRun]);

  const resolvedTool: ToolDoctorEntry | null = resolvedCheck
    ? (doctorToolsById.get(resolvedCheck.id) ?? null)
    : null;

  const filteredLog = useMemo(() => {
    const raw = resolvedCheck?.rawOutput ?? "";
    if (!raw) return { text: "", totalLines: 0, matchedLines: 0 };
    const lines = raw.split(/\r?\n/);
    const needle = logQuery.trim().toLowerCase();
    if (!needle) return { text: raw, totalLines: lines.length, matchedLines: lines.length };
    const kept = lines.filter(l => l.toLowerCase().includes(needle));
    return { text: kept.join("\n"), totalLines: lines.length, matchedLines: kept.length };
  }, [resolvedCheck?.rawOutput, logQuery]);

  if (!activeTarget) {
    return (
      <Sheet open={false} onOpenChange={() => {}} title="" placement="right" floating size="xl">
        {null}
      </Sheet>
    );
  }

  const hooksNeedUpgrade =
    Boolean(state?.hooks) &&
    state!.hooks.state === "synced" &&
    state!.hooks.supportsHashApproval === false;

  if (activeTarget.kind === "violation" && liveViolation) {
    const trace = traceByPath[liveViolation.path] ?? null;
    const hits = trace?.hits ?? [];
    const displayMtime = liveViolation.modifiedAt ?? trace?.modifiedAt ?? null;
    const displaySha = liveViolation.contentSha256 ?? trace?.contentSha256 ?? approvedMatch?.approval.contentSha256 ?? null;
    const canRevert = liveViolation.source !== "untracked" && Boolean(bridge?.governanceRevertFile);
    const isApproved = Boolean(approvedMatch);

    const handleApprove = async () => {
      if (!bridge?.governanceApproveViolation) return;
      setApproving(true);
      try {
        const reply = await bridge.governanceApproveViolation(
          project.id,
          liveViolation.path,
          liveViolation.reason,
          { worktreeId, note: note.trim() || null },
        );
        if (!reply.ok) {
          toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
          return;
        }
        onStateChange(reply.state);
        setNote("");
        toast.show(`已按当前内容哈希放行：${liveViolation.path}`);
      } catch (err) {
        toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
      } finally {
        setApproving(false);
      }
    };

    const handleRevoke = async () => {
      if (!bridge?.governanceRevokeApproval || !approvedMatch) return;
      setRevoking(true);
      try {
        const reply = await bridge.governanceRevokeApproval(
          project.id,
          approvedMatch.approval.id,
          worktreeId,
        );
        if (!reply.ok) {
          toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
          return;
        }
        onStateChange(reply.state);
        toast.show(`已撤销放行：${approvedMatch.path}`);
      } catch (err) {
        toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
      } finally {
        setRevoking(false);
      }
    };

    const handleRevert = async () => {
      if (!bridge?.governanceRevertFile) return;
      setReverting(true);
      try {
        const reply = await bridge.governanceRevertFile(project.id, liveViolation.path, worktreeId);
        if (!reply.ok) {
          toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
          return;
        }
        onStateChange(reply.state);
        onGitChanged?.();
        setConfirmRevert(false);
        toast.show(`已将 ${liveViolation.path} 还原到 HEAD`);
        onClose();
      } catch (err) {
        toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
      } finally {
        setReverting(false);
      }
    };

    return (
      <Sheet
        open={isOpen}
        onOpenChange={open => {
          if (!open) onClose();
        }}
        placement="right"
        floating
        size="xl"
        scrollable
        title={liveViolation.path}
        subtitle={`${HUMAN_VIOLATION_LABELS[liveViolation.reason] ?? liveViolation.reason} · ${sourceLabel(liveViolation.source)}`}
        icon={
          isApproved ? (
            <IconShieldCheck size={20} className="pj-tone-ok" aria-hidden="true" />
          ) : (
            <IconFileDiff size={20} className="text-destructive" aria-hidden="true" />
          )
        }
        footer={
          <div className="pj-gov-drawer-footer" data-gov-drawer-footer>
            {isApproved && approvedMatch ? (
              <div className="flex w-full flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-1.5">
                  <Button
                    variant="secondary"
                    size="compact"
                    tone="danger"
                    loading={revoking}
                    onClick={() => void handleRevoke()}
                  >
                    {"撤销批准"}
                  </Button>
                  <OpenWithMenu
                    targetKind="file"
                    title={`打开 ${liveViolation.path}`}
                    onOpen={appId => onOpenFile(appId, liveViolation.path)}
                  />
                </div>
                <Button variant="secondary" size="compact" onClick={onClose}>
                  {"关闭"}
                </Button>
              </div>
            ) : (
              <div className="flex w-full flex-col gap-2.5">
                {confirmRevert ? (
                  <div className="pj-gov-confirm-strip" data-gov-revert-confirm>
                    <div className="flex min-w-0 flex-1 items-center gap-2 text-micro text-foreground">
                      <IconAlertTriangle size={14} className="shrink-0 text-destructive" aria-hidden="true" />
                      <span>{"将丢弃该文件的本地修改并还原至 HEAD（仅影响当前已跟踪文件），确认继续？"}</span>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <Button variant="ghost" size="compact" onClick={() => setConfirmRevert(false)}>
                        {"取消"}
                      </Button>
                      <Button
                        variant="secondary"
                        tone="danger"
                        size="compact"
                        loading={reverting}
                        onClick={() => void handleRevert()}
                      >
                        {"确认还原"}
                      </Button>
                    </div>
                  </div>
                ) : (
                  <>
                    <input
                      type="text"
                      className="pj-gov-note-input"
                      value={note}
                      onChange={e => setNote(e.target.value)}
                      placeholder="批准说明（选填，例如：确认更新项目规则，后续若再改动将自动重新拦截）"
                      aria-label="批准说明"
                      data-gov-approval-note
                    />
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        {canRevert ? (
                          <Button
                            variant="ghost"
                            tone="danger"
                            size="compact"
                            leadingIcon={IconArrowBackUp}
                            onClick={() => setConfirmRevert(true)}
                          >
                            {"还原到 HEAD"}
                          </Button>
                        ) : (
                          <Button
                            variant="ghost"
                            size="compact"
                            leadingIcon={IconFolder}
                            onClick={() => void bridge?.openFolder(project.id, worktreeId)}
                          >
                            {"打开所在目录"}
                          </Button>
                        )}
                        <AgentHandoffButton
                          variant="ghost"
                          label="交接给 Agent"
                          copiedLabel="已复制"
                          handoffTag="gov-drawer-violation"
                          getPack={() => buildGovernanceViolationHandoff(handoffCtx)}
                        />
                      </div>
                      <Button
                        variant="primary"
                        size="compact"
                        leadingIcon={IconCheck}
                        loading={approving}
                        disabled={!bridge?.governanceApproveViolation}
                        onClick={() => void handleApprove()}
                      >
                        {"批准本次改动并放行"}
                      </Button>
                    </div>
                  </>
                )}
              </div>
            )}
          </div>
        }
      >
        <div className="flex flex-col gap-4 pb-2" data-gov-drawer="violation">
          {/* Meta Chips */}
          <div className="pj-gov-drawer-meta">
            <span className={"pj-pill " + (isApproved ? "pj-pill-ok" : "pj-pill-error")}>
              {isApproved ? "已按当前哈希放行" : (HUMAN_VIOLATION_LABELS[liveViolation.reason] ?? liveViolation.reason)}
            </span>
            {liveViolation.matchedRule ? (
              <span className="pj-pill pj-pill-neutral font-mono" title={`命中规则：${liveViolation.matchedRule}`}>
                {`命中规则：${liveViolation.matchedRule}`}
              </span>
            ) : null}
            <span className="pj-pill pj-pill-neutral">{sourceLabel(liveViolation.source)}</span>
            {displayMtime ? (
              <span className="inline-flex items-center gap-1 text-micro text-muted-foreground tabular-nums">
                <IconClock size={12} aria-hidden="true" />
                <span>{formatClockTime(displayMtime)}</span>
              </span>
            ) : null}
            {(liveViolation.added || liveViolation.removed) ? (
              <span className="inline-flex items-center gap-1 font-mono text-micro tabular-nums">
                {liveViolation.added ? <span className="pj-diff-add">{`+${liveViolation.added}`}</span> : null}
                {liveViolation.removed ? <span className="pj-diff-del">{`-${liveViolation.removed}`}</span> : null}
              </span>
            ) : null}
            {displaySha ? (
              <code className="pj-pill pj-pill-neutral font-mono" title={`SHA-256: ${displaySha}`}>
                {`sha256:${displaySha.slice(0, 8)}`}
              </code>
            ) : null}
          </div>

          {/* Stale Approval Notice */}
          {staleMatch && !isApproved ? (
            <div className="pj-gov-drawer-callout" data-tone="warn" data-gov-stale-notice>
              <IconAlertTriangle size={15} className="shrink-0 pj-tone-warn" aria-hidden="true" />
              <div className="flex min-w-0 flex-1 flex-col gap-0.5 text-micro">
                <strong className="font-semibold text-foreground">{"上次批准已自动失效，需重新确认"}</strong>
                <span className="text-muted-foreground">
                  {`此前于 ${formatClockTime(staleMatch.approvedAt)} 批准的版本（${staleMatch.approvedSha256.slice(0, 8)}）在后续被再次修改，门禁已自动恢复严格拦截。`}
                </span>
              </div>
            </div>
          ) : null}

          {/* Active Approval Card */}
          {approvedMatch ? (
            <div className="pj-gov-drawer-callout" data-tone="ok" data-gov-approved-card>
              <IconShieldCheck size={15} className="shrink-0 pj-tone-ok" aria-hidden="true" />
              <div className="flex min-w-0 flex-1 flex-col gap-1 text-micro">
                <div className="flex flex-wrap items-center gap-2">
                  <strong className="font-semibold text-foreground">{"本次改动已人工批准放行"}</strong>
                  <span className="text-muted-foreground tabular-nums">
                    {formatClockTime(approvedMatch.approval.approvedAt)}
                  </span>
                </div>
                <span className="text-muted-foreground">{approvedMatch.approval.note}</span>
                <span className="text-muted-foreground">
                  {"放行记录保存在 Helm 应用数据目录并同步至本工作树私有 Git 校验表，不修改业务仓库；若该文件再次发生变动将自动重新拦截。"}
                </span>
                {hooksNeedUpgrade ? (
                  <div className="mt-1 flex flex-wrap items-center gap-2">
                    <span className="pj-tone-warn">{"当前仓库 Git Hooks 为旧版本，升级后命令行 git commit 也可同步识别单文件哈希放行。"}</span>
                    <Button variant="secondary" size="compact" leadingIcon={IconGitBranch} onClick={onOpenHooksSheet}>
                      {"升级 Hooks"}
                    </Button>
                  </div>
                ) : null}
              </div>
            </div>
          ) : null}

          {/* Session Provenance Section */}
          <div className="pj-gov-drawer-section" data-gov-drawer-provenance>
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5">
                <IconHistory size={14} className="text-muted-foreground" aria-hidden="true" />
                <strong className="text-caption font-semibold text-foreground">{"来源会话与触发步骤"}</strong>
              </div>
              {traceLoading && !trace ? (
                <span className="text-micro text-muted-foreground">{"正在回溯近期会话…"}</span>
              ) : null}
            </div>

            {hits.length > 0 ? (
              <div className="flex flex-col gap-2">
                {hits.slice(0, 4).map(hit => (
                  <div
                    key={`${hit.sessionKey}:${hit.itemIndex}`}
                    className="pj-gov-prov-card"
                    data-gov-prov-hit={hit.sessionKey}
                  >
                    <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-1.5">
                        <AgentMark agent={hit.agent} variant="icon" size={16} />
                        <span className="truncate text-caption font-medium text-foreground" title={hit.sessionTitle ?? hit.sessionId}>
                          {hit.sessionTitle || hit.sessionId}
                        </span>
                      </div>
                      <Button
                        variant="secondary"
                        size="compact"
                        trailingIcon={IconArrowRight}
                        onClick={() => {
                          onClose();
                          onJumpSessionHit(hit);
                        }}
                      >
                        {`前往第 ${hit.turnNumber} 轮`}
                      </Button>
                    </div>
                    <div className="flex flex-wrap items-center gap-2 text-micro text-muted-foreground tabular-nums">
                      <span className="font-mono text-foreground">{`第 ${hit.turnNumber} 轮`}</span>
                      <span className="font-mono">{hit.toolName}</span>
                      {hit.at ? <span>{formatClockTime(hit.at)}</span> : null}
                      {hit.calls > 1 ? <span>{`本会话共改动 ${hit.calls} 次`}</span> : null}
                      {(hit.added > 0 || hit.removed > 0) ? (
                        <span className="inline-flex items-center gap-1 font-mono">
                          {hit.added > 0 ? <span className="pj-diff-add">{`+${hit.added}`}</span> : null}
                          {hit.removed > 0 ? <span className="pj-diff-del">{`-${hit.removed}`}</span> : null}
                        </span>
                      ) : null}
                    </div>
                    {hit.promptSnippet ? (
                      <p className="pj-gov-prov-prompt text-micro text-muted-foreground">
                        {`「${hit.promptSnippet}」`}
                      </p>
                    ) : null}
                  </div>
                ))}
              </div>
            ) : (
              <div className="pj-gov-prov-empty text-micro text-muted-foreground">
                {traceLoading
                  ? "正在扫描本工作树关联的本地 Agent 会话，查找修改该文件的具体步骤…"
                  : "未在近期本地 Agent 会话记录中查到对该文件的编辑工具调用（可能为本地编辑器手动修改、终端命令写入，或发生在更早会话中）。"}
              </div>
            )}
          </div>

          {/* Inline SplitDiff Section */}
          <div className="pj-gov-drawer-section" data-gov-drawer-diff>
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5">
                <IconFileDiff size={14} className="text-muted-foreground" aria-hidden="true" />
                <strong className="text-caption font-semibold text-foreground">{"当前文件改动 Diff"}</strong>
              </div>
              <OpenWithMenu
                targetKind="file"
                title={`在外部编辑器打开 ${liveViolation.path}`}
                onOpen={appId => onOpenFile(appId, liveViolation.path)}
              />
            </div>

            {diffLoading ? (
              <div className="pj-gov-prov-empty text-micro text-muted-foreground">{"正在加载文件差异…"}</div>
            ) : diffError ? (
              <div className="pj-gov-prov-empty text-micro text-muted-foreground">{diffError}</div>
            ) : diff && diff.diff.trim() ? (
              <div className="pj-gov-drawer-diff-box">
                <SplitDiff
                  text={diff.diff}
                  filePath={liveViolation.path}
                  added={liveViolation.added ?? undefined}
                  removed={liveViolation.removed ?? undefined}
                  truncated={diff.truncated}
                  defaultMode="unified"
                  embedded
                />
              </div>
            ) : (
              <div className="pj-gov-prov-empty text-micro text-muted-foreground">
                {"当前工作区未检测到文本行差异（可能为文件权限改动或已恢复一致）。"}
              </div>
            )}
          </div>
        </div>
      </Sheet>
    );
  }

  // Check Detail & Raw Output View
  const check = resolvedCheck;
  const display = check
    ? getCheckDisplay(check.id, check.name, check.layer, resolvedTool?.reason)
    : { title: activeTarget.kind === "check" ? activeTarget.checkId : "", category: "检查", purpose: "" };
  const isRerunning = Boolean(check && rerunningCheckIds.has(check.id));

  return (
    <Sheet
      open={isOpen}
      onOpenChange={open => {
        if (!open) onClose();
      }}
      placement="right"
      floating
      size="xl"
      scrollable
      title={display.title}
      subtitle={display.purpose || display.category}
      icon={<IconTerminal2 size={20} className="text-muted-foreground" aria-hidden="true" />}
      footer={
        check ? (
          <div className="flex w-full flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-1.5">
              {bridge?.governanceRunCheck ? (
                <Button
                  variant="secondary"
                  size="compact"
                  leadingIcon={IconPlayerPlay}
                  loading={isRerunning}
                  onClick={() => void onRerunCheck(check.id)}
                >
                  {"重跑此项"}
                </Button>
              ) : null}
              <AgentHandoffButton
                variant="ghost"
                label="交接本项给 Agent"
                copiedLabel="已复制"
                handoffTag={`gov-drawer-check-${check.id}`}
                getPack={() => buildGovernanceCheckHandoff(handoffCtx, check, resolvedTool)}
              />
            </div>
            <Button variant="secondary" size="compact" onClick={onClose}>
              {"关闭"}
            </Button>
          </div>
        ) : undefined
      }
    >
      {check ? (
        <div className="flex flex-col gap-4 pb-2" data-gov-drawer="check">
          <div className="pj-gov-drawer-meta">
            <span className={`pj-pill ${statusPillClass(check.status)}`}>
              {GATE_STATUS_LABELS[check.status]}
            </span>
            <span className="pj-pill pj-pill-neutral">{display.category}</span>
            {check.exitCode !== null && check.exitCode !== undefined ? (
              <code className="pj-pill pj-pill-neutral font-mono">{`exit ${check.exitCode}`}</code>
            ) : null}
            <span className="font-mono text-micro text-muted-foreground tabular-nums">
              {formatDurationMs(check.durationMs)}
            </span>
          </div>

          <p className="text-caption text-foreground">{cleanCheckSummary(check, resolvedTool)}</p>

          {check.commandPreview ? (
            <div className="pj-gov-cmd-box">
              <code className="min-w-0 flex-1 break-all font-mono text-micro text-muted-foreground">
                {check.commandPreview}
              </code>
              <CopyActionButton
                text={check.commandPreview}
                label="复制命令"
                variant="ghost"
              />
            </div>
          ) : null}

          {check.diagnostics.length > 0 ? (
            <div className="pj-gov-drawer-section" data-gov-drawer-diags>
              <strong className="text-caption font-semibold text-foreground">
                {`命中诊断 (${check.diagnostics.length}${check.truncated ? "+" : ""})`}
              </strong>
              <div className="flex flex-col">
                {check.diagnostics.map((d, idx) => {
                  const trace = d.file ? traceByPath[d.file] ?? null : null;
                  const hit = trace?.hits?.[0] ?? null;
                  return (
                    <div key={`${check.id}:d:${idx}`} className="pj-gov-diag-row">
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
                        {hit ? (
                          <div className="mt-1.5 flex flex-wrap items-center gap-2">
                            <button
                              type="button"
                              className="pj-gov-prov-chip"
                              title={hit.promptSnippet ? `该轮指令：${hit.promptSnippet}` : "跳转到关联会话步骤"}
                              onClick={() => {
                                onClose();
                                onJumpSessionHit(hit);
                              }}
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
                        ) : d.file && trace ? (
                          <span className="mt-1 inline-block text-micro text-muted-foreground">
                            {"未匹配到近期 Agent 会话，可能为本地手动修改"}
                          </span>
                        ) : d.file && traceLoading ? (
                          <span className="mt-1 inline-block text-micro text-muted-foreground">
                            {"正在回溯关联 Agent 会话…"}
                          </span>
                        ) : null}
                      </div>
                      <div className="flex shrink-0 items-center gap-0.5">
                        <AgentHandoffIconButton
                          label={`复制单点问题交接单：${d.file ?? check.name}`}
                          handoffTag={`gov-drawer-diag-${check.id}`}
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
              </div>
            </div>
          ) : null}

          {/* Raw Output Log Section */}
          <div className="pj-gov-drawer-section" data-gov-drawer-rawlog>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <strong className="text-caption font-semibold text-foreground">{"完整原始输出（已脱敏）"}</strong>
              {check.rawOutput ? (
                <div className="flex items-center gap-1.5">
                  <div className="w-56 min-w-0">
                    <SearchField
                      value={logQuery}
                      onChange={setLogQuery}
                      placeholder="筛选日志关键词…"
                      variant="filled"
                      aria-label="筛选原始输出日志"
                    />
                  </div>
                  <CopyActionButton
                    text={check.rawOutput}
                    label="复制输出"
                    toastText="已复制原始检查输出"
                    variant="secondary"
                  />
                </div>
              ) : null}
            </div>
            {check.rawOutput ? (
              <>
                {logQuery.trim() ? (
                  <span className="text-micro text-muted-foreground tabular-nums">
                    {`匹配 ${filteredLog.matchedLines} / ${filteredLog.totalLines} 行`}
                  </span>
                ) : null}
                <pre className="pj-gov-raw-log" data-gov-raw-log-pre>
                  {filteredLog.text || "无匹配关键词的输出行。"}
                </pre>
              </>
            ) : (
              <div className="pj-gov-prov-empty text-micro text-muted-foreground">
                {"该检查项为内置确定性检查或未产生额外终端输出。"}
              </div>
            )}
          </div>
        </div>
      ) : (
        <div className="pj-gov-prov-empty text-micro text-muted-foreground">{"未找到对应的检查记录。"}</div>
      )}
    </Sheet>
  );
}
