import { useEffect, useMemo, useState } from "react";
import {
  IconAlertTriangle,
  IconCheck,
  IconFileCheck,
  IconFileText,
  IconGitBranch,
  IconLock,
  IconPlayerPlay,
  IconPlayerStop,
  IconPlus,
  IconRefresh,
  IconShieldCheck,
  IconTrash,
} from "@tabler/icons-react";
import {
  Banner,
  Button,
  CodeBlock,
  CopyButton,
  Disclosure,
  EmptyState,
  Form,
  OpenWithMenu,
  Select,
  Sheet,
  Switch,
  TextArea,
  TextField,
  toast,
} from "@ui/kit";
import {
  BREAKER_LEVEL_LABELS,
  CONTRACT_STAGE_LABELS,
  GATE_STATUS_LABELS,
  GATE_TIER_SHORT_LABELS,
  HOOK_SYNC_STATE_LABELS,
  OVERALL_STATUS_LABELS,
  VIOLATION_REASON_LABELS,
  getProjectBridge,
  governanceErrorMessage,
  statusPillClass,
  type AcceptanceCriterion,
  type CheckRunResult,
  type ContractStage,
  type EvidenceLedgerEntry,
  type GateTier,
  type ProjectEntry,
  type ProjectGovernanceState,
  type ProtectedViolation,
  type SessionRow,
} from "@ui/data";

const STAGE_OPTIONS: { value: ContractStage; label: string }[] = [
  { value: "specify", label: CONTRACT_STAGE_LABELS.specify },
  { value: "plan", label: CONTRACT_STAGE_LABELS.plan },
  { value: "implement", label: CONTRACT_STAGE_LABELS.implement },
  { value: "verify", label: CONTRACT_STAGE_LABELS.verify },
  { value: "ready", label: CONTRACT_STAGE_LABELS.ready },
];

function formatDurationMs(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

function formatRunWhen(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return `${d.getMonth() + 1}/${d.getDate()} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

async function copyPlainText(text: string, okToast?: string): Promise<boolean> {
  try {
    if (window.usageBridge?.copyText) {
      await window.usageBridge.copyText(text);
    } else if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
    } else {
      return false;
    }
    if (okToast) toast.show(okToast);
    return true;
  } catch {
    return false;
  }
}

export function GovernanceTopbarPill({
  state,
  running,
  onClick,
}: {
  state: ProjectGovernanceState | null;
  running: boolean;
  onClick: () => void;
}) {
  if (!state) return null;
  const violationCount = state.liveViolations.length;
  const breakerTripped = state.circuitBreaker?.level === "tripped";
  const latest = state.latestRun ?? null;
  let pillClass = "pj-pill-neutral";
  let label = "治理待体检";
  if (running) {
    pillClass = "pj-pill-head";
    label = "门禁体检中…";
  } else if (violationCount > 0) {
    pillClass = "pj-pill-error";
    label = `受保护越界 ${violationCount}`;
  } else if (breakerTripped) {
    pillClass = "pj-pill-error";
    label = `熔断 · 连败 ${state.circuitBreaker.consecutiveFailures}`;
  } else if (latest) {
    pillClass = statusPillClass(latest.overallStatus);
    const cov = `${latest.coverage.executed}/${latest.coverage.applicable}`;
    if (latest.overallStatus === "pass") {
      label = state.latestMatchesHead ? `门禁通过 ${cov}` : `门禁已过期`;
      if (!state.latestMatchesHead) pillClass = "pj-pill-warn";
    } else if (latest.overallStatus === "partial") {
      label = `部分覆盖 ${cov}`;
    } else if (latest.overallStatus === "blocked") {
      label = `门禁受阻`;
    } else if (latest.overallStatus === "fail") {
      label = `门禁失败 ${latest.coverage.failed}`;
    } else {
      label = `未体检`;
    }
  } else if (state.doctor.applicableCount > 0) {
    label = `工具 ${state.doctor.installedCount}/${state.doctor.applicableCount}`;
  }

  return (
    <button
      type="button"
      data-project-governance-pill
      className={`pj-pill ${pillClass} shrink-0 cursor-pointer tabular-nums`}
      onClick={onClick}
      title="查看项目 AI 工程治理体检、任务合同与证据台账"
    >
      {violationCount > 0 ? (
        <IconLock size={12} aria-hidden="true" />
      ) : breakerTripped ? (
        <IconAlertTriangle size={12} aria-hidden="true" />
      ) : (
        <IconShieldCheck size={12} aria-hidden="true" />
      )}
      <span>{label}</span>
    </button>
  );
}

export function GovernanceDoctorSection({
  project,
  worktreeId,
  state,
  loading,
  onStateChange,
  onOpenDoc,
  onRefresh,
}: {
  project: ProjectEntry;
  worktreeId: string | null;
  state: ProjectGovernanceState | null;
  loading: boolean;
  onStateChange: (next: ProjectGovernanceState) => void;
  onOpenDoc: (relPath: string) => void;
  onRefresh: () => void;
}) {
  const bridge = getProjectBridge();
  const [creatingReview, setCreatingReview] = useState(false);

  if (!bridge?.governanceState) {
    return null;
  }

  const handleInitReview = async () => {
    if (!bridge.governanceInitReview) return;
    setCreatingReview(true);
    const reply = await bridge.governanceInitReview(project.id, { worktreeId });
    setCreatingReview(false);
    if (!reply.ok) {
      toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    onStateChange(reply.state);
    if (reply.result.created) {
      toast.show("已生成 REVIEW.md 评审规范模板");
      onOpenDoc(reply.result.path);
    } else {
      toast.show("仓库已存在 REVIEW.md");
      onOpenDoc(reply.result.path);
    }
  };

  const doctor = state?.doctor ?? null;
  const applicableTools = doctor?.tools.filter(t => t.applicable) ?? [];

  return (
    <div className="mt-4 flex flex-col gap-2 border-t border-border/60 pt-3" data-governance-doctor>
      <div className="flex items-center justify-between gap-2">
        <span className="text-micro font-semibold text-muted-foreground">{"AI 工程治理工具链体检 (Toolchain Doctor)"}</span>
        <div className="flex items-center gap-1.5">
          {doctor ? (
            <span className={"pj-pill tabular-nums " + (doctor.installedCount === doctor.applicableCount && doctor.applicableCount > 0 ? "pj-pill-ok" : "pj-pill-warn")}>
              {`已就绪 ${doctor.installedCount}/${doctor.applicableCount}`}
            </span>
          ) : null}
          <Button variant="ghost" size="compact" leadingIcon={IconRefresh} loading={loading} onClick={onRefresh}>
            {"复检"}
          </Button>
        </div>
      </div>

      {!doctor ? (
        <span className="text-micro text-muted-foreground">{"正在探测当前仓库适用的静态分析与测试工具…"}</span>
      ) : (
        <>
          <div className="flex flex-wrap items-center gap-1.5">
            {doctor.docs.hasReviewMd && doctor.docs.reviewMdPath ? (
              <button
                type="button"
                className="pj-pill pj-pill-ok cursor-pointer"
                onClick={() => onOpenDoc(doctor.docs.reviewMdPath!)}
                title="点击打开 REVIEW.md 评审规范"
              >
                <IconFileCheck size={12} aria-hidden="true" />
                <span>{"REVIEW.md 已就绪"}</span>
              </button>
            ) : (
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconPlus}
                loading={creatingReview}
                onClick={() => void handleInitReview()}
              >
                {"生成 REVIEW.md 评审规范"}
              </Button>
            )}
            {doctor.docs.hasAgentsMd && doctor.docs.agentsMdPath ? (
              <button
                type="button"
                className="pj-pill pj-pill-ok cursor-pointer"
                onClick={() => onOpenDoc(doctor.docs.agentsMdPath!)}
              >
                <IconFileText size={12} aria-hidden="true" />
                <span>{doctor.docs.agentsMdPath}</span>
              </button>
            ) : (
              <span className="pj-pill pj-pill-neutral">{"未发现 AGENTS.md"}</span>
            )}
            {doctor.docs.hasPolicyFile ? (
              <span className="pj-pill pj-pill-ok">{".helm/policy.json 已启用"}</span>
            ) : null}
            {doctor.docs.hasAllowFile ? (
              <span className="pj-pill pj-pill-neutral">{".deslop-please.allow 基线"}</span>
            ) : null}
            {state?.hooks ? (
              <span
                className={
                  "pj-pill " +
                  (state.hooks.state === "synced"
                    ? "pj-pill-ok"
                    : state.hooks.state === "not_git"
                      ? "pj-pill-neutral"
                      : "pj-pill-warn")
                }
                title={state.hooks.summary}
              >
                {`Git Hooks：${HOOK_SYNC_STATE_LABELS[state.hooks.state]}`}
              </span>
            ) : null}
          </div>

          <div className="flex flex-col gap-1.5">
            {applicableTools.map(tool => (
              <div key={tool.id} className="pj-test-row">
                <div className="flex min-w-0 items-center justify-between gap-2">
                  <span className="flex min-w-0 items-center gap-1.5">
                    <span className="pj-pill pj-pill-neutral shrink-0">{tool.layer}</span>
                    <span className="pj-pill pj-pill-neutral shrink-0">{GATE_TIER_SHORT_LABELS[tool.tier]}</span>
                    <strong className="truncate text-caption font-medium text-foreground">{tool.name}</strong>
                  </span>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {tool.installed ? (
                      <span className="pj-pill pj-pill-ok tabular-nums" title={tool.resolvedPath ?? undefined}>
                        {tool.version ?? "已安装"}
                      </span>
                    ) : (
                      <>
                        <span className="pj-pill pj-pill-warn">{"未安装 · 未覆盖"}</span>
                        <CopyButton
                          size="compact"
                          label="复制安装命令"
                          onCopy={() => copyPlainText(tool.installHint, `已复制：${tool.installHint}`)}
                        />
                      </>
                    )}
                  </div>
                </div>
                <span className="text-micro text-muted-foreground">{tool.reason}</span>
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  );
}

export function GovernanceContractCard({
  project,
  worktreeId,
  state,
  onStateChange,
}: {
  project: ProjectEntry;
  worktreeId: string | null;
  state: ProjectGovernanceState | null;
  onStateChange: (next: ProjectGovernanceState) => void;
}) {
  const bridge = getProjectBridge();
  const contract = state?.contract ?? null;
  const policy = state?.policy ?? null;

  const [contractSheetOpen, setContractSheetOpen] = useState(false);
  const [title, setTitle] = useState("");
  const [goal, setGoal] = useState("");
  const [stage, setStage] = useState<ContractStage>("implement");
  const [allowedText, setAllowedText] = useState("");
  const [forbiddenText, setForbiddenText] = useState("");
  const [acceptanceText, setAcceptanceText] = useState("");
  const [savingContract, setSavingContract] = useState(false);

  const [policySheetOpen, setPolicySheetOpen] = useState(false);
  const [protectedText, setProtectedText] = useState("");
  const [allowProtected, setAllowProtected] = useState(false);
  const [savingPolicy, setSavingPolicy] = useState(false);

  const [hooksSheetOpen, setHooksSheetOpen] = useState(false);
  const [overwriteHooks, setOverwriteHooks] = useState(false);
  const [syncingHooks, setSyncingHooks] = useState(false);

  useEffect(() => {
    if (!contractSheetOpen) return;
    setTitle(contract?.title ?? "");
    setGoal(contract?.goal ?? "");
    setStage(contract?.stage ?? "implement");
    setAllowedText((contract?.allowedPaths ?? []).join("\n"));
    setForbiddenText((contract?.forbiddenPaths ?? []).join("\n"));
    setAcceptanceText((contract?.acceptance ?? []).map(a => a.text).join("\n"));
  }, [contractSheetOpen, contract]);

  useEffect(() => {
    if (!policySheetOpen || !policy) return;
    setProtectedText(policy.protectedPaths.join("\n"));
    setAllowProtected(policy.allowProtectedEdits);
  }, [policySheetOpen, policy]);

  useEffect(() => {
    if (!hooksSheetOpen) return;
    setOverwriteHooks(false);
  }, [hooksSheetOpen]);

  if (!bridge?.governanceSaveContract) return null;

  const splitLines = (raw: string) => raw.split(/\r?\n/).map(s => s.trim()).filter(Boolean);

  const handleSaveContract = async () => {
    if (!bridge.governanceSaveContract || !title.trim() || !goal.trim()) return;
    setSavingContract(true);
    const existingByText = new Map((contract?.acceptance ?? []).map(a => [a.text.trim(), a]));
    const acceptance: AcceptanceCriterion[] = splitLines(acceptanceText).map((text, idx) => {
      const prev = existingByText.get(text);
      return prev ?? { id: `ac-${idx + 1}`, text, checked: false };
    });
    const reply = await bridge.governanceSaveContract(
      project.id,
      {
        taskId: contract?.taskId ?? null,
        title: title.trim(),
        goal: goal.trim(),
        stage,
        baseSha: contract?.baseSha ?? state?.headSha ?? null,
        allowedPaths: splitLines(allowedText),
        forbiddenPaths: splitLines(forbiddenText),
        acceptance,
      },
      worktreeId,
    );
    setSavingContract(false);
    if (!reply.ok) {
      toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    onStateChange(reply.state);
    setContractSheetOpen(false);
    toast.show("已冻结任务合同与路径边界");
  };

  const handleToggleAcceptance = async (criterionId: string) => {
    if (!bridge.governanceSaveContract || !contract) return;
    const nextAcc = contract.acceptance.map(a => (a.id === criterionId ? { ...a, checked: !a.checked } : a));
    const reply = await bridge.governanceSaveContract(
      project.id,
      {
        taskId: contract.taskId,
        title: contract.title,
        goal: contract.goal,
        stage: contract.stage,
        baseSha: contract.baseSha ?? null,
        allowedPaths: contract.allowedPaths,
        forbiddenPaths: contract.forbiddenPaths,
        acceptance: nextAcc,
      },
      worktreeId,
    );
    if (reply.ok) onStateChange(reply.state);
  };

  const handleClearContract = async () => {
    if (!bridge.governanceClearContract) return;
    const reply = await bridge.governanceClearContract(project.id, worktreeId);
    if (!reply.ok) {
      toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    onStateChange(reply.state);
    toast.show("已清除当前任务合同");
  };

  const handleSavePolicy = async () => {
    if (!bridge.governanceSavePolicy || !policy) return;
    setSavingPolicy(true);
    const reply = await bridge.governanceSavePolicy(
      project.id,
      {
        version: policy.version || 1,
        protectedPaths: splitLines(protectedText),
        allowProtectedEdits: allowProtected,
        maxDiagnosticsInPrompt: policy.maxDiagnosticsInPrompt || 25,
      },
      worktreeId,
    );
    setSavingPolicy(false);
    if (!reply.ok) {
      toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    onStateChange(reply.state);
    setPolicySheetOpen(false);
    toast.show("已保存 .helm/policy.json 受保护路径策略");
  };

  const handleSyncHooks = async () => {
    if (!bridge.governanceSyncHooks || !state?.hooks) return;
    setSyncingHooks(true);
    const reply = await bridge.governanceSyncHooks(project.id, {
      worktreeId,
      overwrite: overwriteHooks,
      runInstall: state.hooks.lefthookInstalled,
    });
    setSyncingHooks(false);
    if (!reply.ok) {
      toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    onStateChange(reply.state);
    toast.show(reply.result.message, {
      tone: reply.result.wroteConfig && (!reply.result.ranInstall || reply.result.installOk) ? undefined : "warn",
    });
    if (reply.result.wroteConfig) {
      setHooksSheetOpen(false);
    }
  };

  const hooks = state?.hooks ?? null;

  return (
    <div className="mb-3 flex flex-col gap-2 rounded-xl bg-surface-1 p-3" data-governance-contract>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="flex items-center gap-1.5 text-caption font-semibold text-foreground">
          <IconShieldCheck size={14} className="text-muted-foreground" aria-hidden="true" />
          <span>{"当前任务合同与受保护路径"}</span>
        </span>
        <div className="flex flex-wrap items-center gap-1">
          {hooks && hooks.state !== "not_git" && bridge.governanceSyncHooks ? (
            <Button
              variant="ghost"
              size="compact"
              leadingIcon={IconGitBranch}
              onClick={() => setHooksSheetOpen(true)}
            >
              {hooks.state === "synced" ? "Hooks 已同步" : "同步 Hooks"}
            </Button>
          ) : null}
          <Button variant="ghost" size="compact" leadingIcon={IconLock} onClick={() => setPolicySheetOpen(true)}>
            {"受保护路径"}
          </Button>
          <Button variant="secondary" size="compact" onClick={() => setContractSheetOpen(true)}>
            {contract ? "编辑合同" : "新建合同"}
          </Button>
          {contract ? (
            <Button variant="ghost" size="compact" leadingIcon={IconTrash} onClick={() => void handleClearContract()}>
              {"清除"}
            </Button>
          ) : null}
        </div>
      </div>

      {contract ? (
        <div className="flex flex-col gap-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <strong className="text-caption font-semibold text-foreground">{contract.title}</strong>
            <span className="pj-pill pj-pill-head">{CONTRACT_STAGE_LABELS[contract.stage]}</span>
            <code className="pj-pill pj-pill-neutral font-mono" title={`合同摘要：${contract.contractDigest}`}>
              {`#${contract.contractDigest.slice(0, 8)}`}
            </code>
            {contract.baseSha ? (
              <code className="pj-pill pj-pill-branch font-mono">{`base ${contract.baseSha.slice(0, 7)}`}</code>
            ) : null}
          </div>
          <p className="text-micro text-muted-foreground">{contract.goal}</p>

          {contract.allowedPaths.length || contract.forbiddenPaths.length ? (
            <div className="flex flex-wrap gap-1.5 text-micro">
              {contract.allowedPaths.map(p => (
                <span key={`allow:${p}`} className="pj-pill pj-pill-ok font-mono">{`允许 ${p}`}</span>
              ))}
              {contract.forbiddenPaths.map(p => (
                <span key={`deny:${p}`} className="pj-pill pj-pill-error font-mono">{`禁止 ${p}`}</span>
              ))}
            </div>
          ) : null}

          {contract.acceptance.length ? (
            <div className="flex flex-col gap-1 pt-1">
              {contract.acceptance.map(item => (
                <label key={item.id} className="flex cursor-pointer items-center gap-2 text-micro text-foreground">
                  <input
                    type="checkbox"
                    checked={item.checked}
                    onChange={() => void handleToggleAcceptance(item.id)}
                  />
                  <span className={item.checked ? "line-through text-muted-foreground" : ""}>{item.text}</span>
                </label>
              ))}
            </div>
          ) : null}
        </div>
      ) : (
        <p className="text-micro text-muted-foreground">
          {"尚未冻结任务合同。建立合同后，Helm 会在每次体检和 PR 前自动核对越界修改与禁止路径（合同保存在应用数据目录，不污染业务仓库）。"}
        </p>
      )}

      <Sheet
        open={contractSheetOpen}
        onOpenChange={setContractSheetOpen}
        title={contract ? "编辑任务合同" : "新建任务合同"}
        description="冻结本轮开发的目标、允许/禁止修改路径与验收清单，生成不可篡改 SHA-256 摘要。"
        size="lg"
      >
        <Form onSubmit={() => void handleSaveContract()} aria-label="保存任务合同">
          <div className="grid gap-3 sm:grid-cols-2">
            <TextField label="任务标题" value={title} onChange={setTitle} placeholder="例如：实现治理 V1 闭环" required />
            <Select aria-label="当前阶段" value={stage} onChange={v => setStage(v as ContractStage)} options={STAGE_OPTIONS} />
          </div>
          <TextArea label="任务目标与范围说明" value={goal} onChange={setGoal} rows={3} placeholder="清晰描述本次要完成的目标与不做事项…" />
          <div className="grid gap-3 sm:grid-cols-2">
            <TextArea
              label="允许修改路径（每行一条 Glob，留空不限）"
              value={allowedText}
              onChange={setAllowedText}
              rows={3}
              placeholder={"crates/helm-governance/**\nui/src/pages/projects/**"}
            />
            <TextArea
              label="禁止修改路径（每行一条 Glob）"
              value={forbiddenText}
              onChange={setForbiddenText}
              rows={3}
              placeholder={"src/**\npackage.json"}
            />
          </div>
          <TextArea
            label="验收标准（每行一条）"
            value={acceptanceText}
            onChange={setAcceptanceText}
            rows={3}
            placeholder={"快速体检与架构守卫全部通过\n新增功能含单元测试覆盖"}
          />
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="ghost" onClick={() => setContractSheetOpen(false)}>{"取消"}</Button>
            <Button variant="primary" type="submit" loading={savingContract}>{"保存并冻结摘要"}</Button>
          </div>
        </Form>
      </Sheet>

      <Sheet
        open={policySheetOpen}
        onOpenChange={setPolicySheetOpen}
        title="受保护治理路径策略 (.helm/policy.json)"
        description="改动下列路径时，门禁将自动阻断放行，防止外部 Agent 偷改规则、白名单或 CI 来过检。"
        size="lg"
      >
        <Form onSubmit={() => void handleSavePolicy()} aria-label="保存受保护路径策略">
          <TextArea
            label="受保护路径清单（每行一条相对路径或 Glob）"
            value={protectedText}
            onChange={setProtectedText}
            rows={6}
          />
          <Switch
            label="临时允许本次提交修改受保护路径（人工明确授权时再开启）"
            checked={allowProtected}
            onChange={setAllowProtected}
          />
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="ghost" onClick={() => setPolicySheetOpen(false)}>{"取消"}</Button>
            <Button variant="primary" type="submit" loading={savingPolicy}>{"保存到仓库 .helm/policy.json"}</Button>
          </div>
        </Form>
      </Sheet>

      <Sheet
        open={hooksSheetOpen}
        onOpenChange={setHooksSheetOpen}
        title="跨终端 Git 提交拦截 (Lefthook)"
        description="将受保护治理路径与本机已装快速门禁同步为 lefthook.yml，使终端或外部 Agent 直接 git commit 时同样受控。"
        size="lg"
        scrollable
      >
        {hooks ? (
          <div className="flex flex-col gap-3">
            <Banner
              tone={hooks.state === "synced" ? "info" : "warn"}
              title={`当前状态：${HOOK_SYNC_STATE_LABELS[hooks.state]}`}
              action={
                !hooks.lefthookInstalled ? (
                  <CopyButton
                    size="compact"
                    label="复制安装命令"
                    onCopy={() => copyPlainText("winget install EvilMartians.Lefthook", "已复制：winget install EvilMartians.Lefthook")}
                  />
                ) : undefined
              }
            >
              {hooks.summary}
              {hooks.lefthookVersion ? `（本机 Lefthook：${hooks.lefthookVersion}）` : ""}
            </Banner>

            <div className="flex flex-col gap-1">
              <div className="flex items-center justify-between gap-2">
                <span className="text-micro font-semibold text-muted-foreground">{"将写入的 lefthook.yml 预览"}</span>
                <CopyButton
                  size="compact"
                  label="复制 YAML"
                  onCopy={() => copyPlainText(hooks.previewYaml, "已复制 lefthook.yml 内容")}
                />
              </div>
              <CodeBlock text={hooks.previewYaml} aria-label="lefthook.yml 配置预览" />
            </div>

            {hooks.configExists && !hooks.managedByHelm ? (
              <Switch
                label={`覆盖仓库既有自定义配置（${hooks.configPath ?? "lefthook.yml"}）`}
                checked={overwriteHooks}
                onChange={setOverwriteHooks}
              />
            ) : null}

            <div className="flex justify-end gap-2 pt-1">
              <Button variant="ghost" onClick={() => setHooksSheetOpen(false)}>{"取消"}</Button>
              <Button
                variant="primary"
                leadingIcon={IconGitBranch}
                loading={syncingHooks}
                disabled={hooks.configExists && !hooks.managedByHelm && !overwriteHooks}
                onClick={() => void handleSyncHooks()}
              >
                {hooks.lefthookInstalled ? "写入并执行 lefthook install" : "仅写入 lefthook.yml"}
              </Button>
            </div>
          </div>
        ) : null}
      </Sheet>
    </div>
  );
}

export function GovernanceGatePanel({
  state,
  loading,
  running,
  onRun,
  onCancel,
  onOpenFile,
}: {
  state: ProjectGovernanceState | null;
  loading: boolean;
  running: boolean;
  onRun: (tier: GateTier) => void;
  onCancel: () => void;
  onOpenFile: (appId: string, relPath: string, line?: number | null) => void;
}) {
  const bridge = getProjectBridge();
  if (!bridge?.governanceRun) {
    return null;
  }

  const latest = state?.latestRun ?? null;
  const liveViolations = state?.liveViolations ?? [];
  const breaker = state?.circuitBreaker ?? null;

  return (
    <div className="flex flex-col gap-3" data-governance-panel>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            variant="primary"
            size="compact"
            leadingIcon={IconPlayerPlay}
            loading={running}
            onClick={() => onRun("quick")}
          >
            {"快速体检 (Tier 1)"}
          </Button>
          <Button
            variant="secondary"
            size="compact"
            leadingIcon={IconShieldCheck}
            disabled={running}
            onClick={() => onRun("pre_commit")}
          >
            {"提交前门禁 (Tier 2)"}
          </Button>
          <Button
            variant="secondary"
            size="compact"
            leadingIcon={IconFileCheck}
            disabled={running}
            onClick={() => onRun("full")}
          >
            {"合并前全量 (Tier 3)"}
          </Button>
          {running ? (
            <Button variant="ghost" size="compact" leadingIcon={IconPlayerStop} onClick={onCancel}>
              {"停止"}
            </Button>
          ) : null}
        </div>
        {latest?.fixPrompt ? (
          <CopyButton
            size="compact"
            label="复制修复指令给 Agent"
            onCopy={() => copyPlainText(latest.fixPrompt, "已复制压缩后的治理诊断与约束指令")}
          />
        ) : null}
      </div>

      {breaker && breaker.level !== "normal" ? (
        <Banner
          tone={breaker.level === "tripped" ? "error" : "warn"}
          title={
            breaker.level === "tripped"
              ? `重试熔断已触发（连续失败 ${breaker.consecutiveFailures}/${breaker.threshold} 次）`
              : `连续失败熔断预警（${breaker.consecutiveFailures}/${breaker.threshold} 次）`
          }
        >
          <div className="flex flex-col gap-1.5 text-micro">
            <span>{breaker.message}</span>
            {breaker.repeatedErrorFingerprints.length ? (
              <div className="flex flex-wrap items-center gap-1">
                <span className="font-medium">{"重复卡点："}</span>
                {breaker.repeatedErrorFingerprints.map(fp => (
                  <code key={fp} className="pj-pill pj-pill-error font-mono">{fp}</code>
                ))}
              </div>
            ) : null}
          </div>
        </Banner>
      ) : null}

      {liveViolations.length ? (
        <Banner tone="error" title={`检测到 ${liveViolations.length} 处审写分离阻断（受保护路径或合同越界）`}>
          <div className="mt-1 flex flex-col gap-1">
            {liveViolations.slice(0, 8).map((v: ProtectedViolation) => (
              <div key={`${v.reason}:${v.path}`} className="flex items-center justify-between gap-2 text-micro">
                <span className="min-w-0 truncate font-mono">{v.path}</span>
                <span className="shrink-0">{`${VIOLATION_REASON_LABELS[v.reason]} (${v.source})`}</span>
              </div>
            ))}
          </div>
        </Banner>
      ) : null}

      {loading && !state ? (
        <EmptyState message="正在读取项目治理状态与证据台账…" />
      ) : latest ? (
        <div className="flex flex-col gap-2 rounded-xl bg-surface-1 p-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className={`pj-pill ${statusPillClass(latest.overallStatus)}`}>
                {OVERALL_STATUS_LABELS[latest.overallStatus]}
              </span>
              <strong className="text-caption font-semibold text-foreground">{latest.verdictLabel}</strong>
            </div>
            <div className="flex flex-wrap items-center gap-1.5 text-micro text-muted-foreground tabular-nums">
              {latest.headSha ? <code className="pj-pill pj-pill-branch font-mono">{latest.headSha.slice(0, 7)}</code> : null}
              <span className={"pj-pill " + (state?.latestMatchesHead ? "pj-pill-ok" : "pj-pill-warn")}>
                {state?.latestMatchesHead ? "匹配当前工作区" : "工作区已变动，建议重检"}
              </span>
              <span>{formatDurationMs(latest.durationMs)}</span>
            </div>
          </div>

          <div className="flex flex-col gap-1.5 pt-1">
            {latest.checks.map((check: CheckRunResult) => (
              <div key={check.id} className="rounded-lg bg-surface-2/70 px-2.5 py-2">
                <div className="flex min-w-0 items-center justify-between gap-2">
                  <span className="flex min-w-0 items-center gap-1.5">
                    <span className={`pj-pill ${statusPillClass(check.status)} shrink-0`}>
                      {GATE_STATUS_LABELS[check.status]}
                    </span>
                    <span className="pj-pill pj-pill-neutral shrink-0">{check.layer}</span>
                    <strong className="truncate text-caption font-medium text-foreground">{check.name}</strong>
                  </span>
                  <span className="shrink-0 font-mono text-micro text-muted-foreground tabular-nums">
                    {check.exitCode !== null && check.exitCode !== undefined ? `exit ${check.exitCode} · ` : ""}
                    {formatDurationMs(check.durationMs)}
                  </span>
                </div>
                <p className="mt-1 text-micro text-muted-foreground">{check.summary}</p>
                {check.diagnostics.length ? (
                  <div className="mt-1.5 flex flex-col gap-1 border-t border-border/50 pt-1.5">
                    {check.diagnostics.slice(0, 12).map((d, idx) => (
                      <div key={`${check.id}:${idx}`} className="flex min-w-0 items-start justify-between gap-2 text-micro">
                        <div className="min-w-0 flex-1">
                          {d.file ? (
                            <code className="mr-1.5 font-mono text-foreground">
                              {d.line ? `${d.file}:${d.line}` : d.file}
                            </code>
                          ) : null}
                          {d.ruleId ? <span className="mr-1.5 font-mono text-muted-foreground">{`[${d.ruleId}]`}</span> : null}
                          <span className="text-muted-foreground">{d.message}</span>
                        </div>
                        {d.file ? (
                          <OpenWithMenu
                            iconOnly
                            targetKind="file"
                            title={`打开 ${d.file}`}
                            onOpen={appId => onOpenFile(appId, d.file!, d.line)}
                          />
                        ) : null}
                      </div>
                    ))}
                  </div>
                ) : null}
              </div>
            ))}
          </div>

          {state && state.recentRuns.length > 1 ? (
            <Disclosure summary={<span className="text-micro text-muted-foreground">{`历史证据台账 (${state.recentRuns.length} 次)`}</span>}>
              <div className="mt-1 flex flex-col gap-1">
                {state.recentRuns.slice(1, 8).map((r: EvidenceLedgerEntry) => (
                  <div key={r.runId} className="flex items-center justify-between gap-2 rounded-lg bg-surface-2/50 px-2 py-1 text-micro">
                    <span className="flex items-center gap-1.5">
                      <span className={`pj-pill ${statusPillClass(r.overallStatus)}`}>{OVERALL_STATUS_LABELS[r.overallStatus]}</span>
                      <span className="text-foreground">{r.verdictLabel}</span>
                    </span>
                    <span className="font-mono text-muted-foreground tabular-nums">
                      {(r.headSha ? `${r.headSha.slice(0, 7)} · ` : "") + formatRunWhen(r.finishedAt)}
                    </span>
                  </div>
                ))}
              </div>
            </Disclosure>
          ) : null}
        </div>
      ) : (
        <div className="rounded-xl bg-surface-1 p-3 text-micro text-muted-foreground">
          {"尚无本地治理证据记录。点击上方「快速体检 (Tier 1)」立刻执行受保护路径校验、循环依赖扫描与秒级静态检查。"}
        </div>
      )}
    </div>
  );
}

export function GovernancePrEvidenceBanner({
  state,
  headBranch = null,
  onInsertSummary,
}: {
  state: ProjectGovernanceState | null;
  headBranch?: string | null;
  onInsertSummary: (markdown: string) => void;
}) {
  if (!state) return null;
  const latest = state.latestRun ?? null;
  const violations = state.liveViolations;
  const branchMismatch = Boolean(state.branch && headBranch && state.branch !== headBranch);

  const tone: "error" | "warn" | "info" =
    branchMismatch
      ? "warn"
      : violations.length > 0 || latest?.overallStatus === "blocked" || latest?.overallStatus === "fail"
        ? "error"
        : !latest || !state.latestMatchesHead || latest.overallStatus === "partial"
          ? "warn"
          : "info";

  const sha = state.headSha?.slice(0, 8) ?? "unborn";
  const summaryMd = latest
    ? [
        "### Helm 本地治理证据摘要",
        `- **精确 HEAD SHA**: \`${latest.headSha ?? "unborn"}\`（分支 \`${latest.branch ?? state.branch ?? "detached"}\` · ${state.latestMatchesHead ? "匹配当前工作区" : "注意：运行后工作区已有新改动"}）`,
        `- **门禁结论**: ${latest.verdictLabel}`,
        ...(state.contract ? [`- **任务合同**: \`${state.contract.taskId}\` · 摘要 \`${state.contract.contractDigest.slice(0, 12)}\``] : []),
        `- **检查明细**: ${latest.checks.map(c => `${c.name}=${GATE_STATUS_LABELS[c.status]}`).join("；")}`,
      ].join("\n")
    : `### Helm 本地治理状态\n- 当前 HEAD \`${sha}\` 尚未运行本地确定性门禁体检。`;

  return (
    <Banner
      tone={tone}
      title={
        branchMismatch
          ? `分支不一致：当前门禁证据属于 ${state.branch}，PR 源分支为 ${headBranch}`
          : violations.length > 0
            ? `合并前预警：${violations.length} 处受保护路径或合同越界改动`
            : latest
              ? `合并前证据 (${latest.headSha?.slice(0, 7) ?? "HEAD"})：${latest.verdictLabel}`
              : `当前分支 HEAD (${sha}) 尚无本地门禁证据`
      }
      action={
        <Button
          variant="secondary"
          size="compact"
          leadingIcon={IconCheck}
          disabled={branchMismatch}
          onClick={() => onInsertSummary(summaryMd)}
        >
          {"写入 PR 说明"}
        </Button>
      }
    >
      {branchMismatch
        ? `为避免把错误分支的提交 SHA 写入 PR，请先切换到 ${headBranch} 对应的 Worktree 重新体检，或将源分支改为 ${state.branch}。`
        : violations.length > 0
          ? `涉及文件：${violations.slice(0, 4).map(v => v.path).join("、")}。请确认是否属于人工明确批准的治理变更。`
          : latest && !state.latestMatchesHead
            ? "提示：最近一次门禁证据已早于当前工作区最新改动，建议先在「计划与测试」重跑提交前门禁。"
            : latest?.overallStatus === "partial"
              ? `存在 ${latest.coverage.missing} 项缺工具未运行的检查，不代表全量通过。`
              : "点击右侧按钮可将精确 HEAD SHA 与证据摘要自动附入 PR 说明。"}
    </Banner>
  );
}

function localTodayKey(): string {
  const now = new Date();
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export function GovernanceBudgetGuardBar({
  project,
  worktreeId,
  state,
  sessions,
  scopeLabel,
  onStateChange,
  onOpenGovernance,
}: {
  project: ProjectEntry;
  worktreeId: string | null;
  state: ProjectGovernanceState | null;
  sessions: SessionRow[];
  scopeLabel?: string;
  onStateChange?: (next: ProjectGovernanceState) => void;
  onOpenGovernance?: () => void;
}) {
  const bridge = getProjectBridge();
  const policy = state?.budgetPolicy ?? null;
  const breaker = state?.circuitBreaker ?? null;

  const [sheetOpen, setSheetOpen] = useState(false);
  const [enabled, setEnabled] = useState(true);
  const [maxFailText, setMaxFailText] = useState("3");
  const [maxSessionText, setMaxSessionText] = useState("15");
  const [maxDailyText, setMaxDailyText] = useState("50");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!sheetOpen || !policy) return;
    setEnabled(policy.enabled);
    setMaxFailText(String(policy.maxConsecutiveFailures));
    setMaxSessionText(String(policy.maxSessionCostUsd));
    setMaxDailyText(String(policy.maxDailyCostUsd));
  }, [sheetOpen, policy]);

  const spendStats = useMemo(() => {
    const today = localTodayKey();
    const recentCutoffMs = Date.now() - 24 * 60 * 60 * 1000;
    let todayCostUsd = 0;
    let maxRecentSessionCostUsd = 0;
    let maxRecentSessionTitle = "";
    for (const s of sessions) {
      let sTotal = 0;
      let activeToday = false;
      for (const day of s.days) {
        const c = day.estimatedCostUsd ?? 0;
        sTotal += c;
        if (day.date === today) {
          todayCostUsd += c;
          activeToday = true;
        }
      }
      const endMs = Date.parse(s.end);
      const isRecent = activeToday || (!Number.isNaN(endMs) && endMs >= recentCutoffMs);
      if (isRecent && sTotal > maxRecentSessionCostUsd) {
        maxRecentSessionCostUsd = sTotal;
        maxRecentSessionTitle = s.title || s.id || s.agent;
      }
    }
    return {
      todayCostUsd,
      maxSessionCostUsd: maxRecentSessionCostUsd,
      maxSessionTitle: maxRecentSessionTitle,
    };
  }, [sessions]);

  if (!state || !policy || !breaker) return null;

  const sessionOver = policy.enabled && spendStats.maxSessionCostUsd >= policy.maxSessionCostUsd;
  const dailyOver = policy.enabled && spendStats.todayCostUsd >= policy.maxDailyCostUsd;
  const breakerTripped = breaker.level === "tripped";
  const breakerWarn = breaker.level === "warn";

  const alertLevel: "error" | "warn" | "ok" =
    breakerTripped || dailyOver || sessionOver ? "error" : breakerWarn ? "warn" : "ok";

  const handleSave = async () => {
    if (!bridge?.governanceSaveBudget) return;
    const parsedFail = Number(maxFailText.trim());
    const parsedSession = Number(maxSessionText.trim());
    const parsedDaily = Number(maxDailyText.trim());
    if (!Number.isFinite(parsedFail) || parsedFail < 1 || parsedFail > 20) {
      toast.show("连续失败熔断次数须为 1–20 的有效数字", { tone: "warn" });
      return;
    }
    if (!Number.isFinite(parsedSession) || parsedSession < 0.5 || parsedSession > 5000) {
      toast.show("单会话费用阈值须在 $0.5–$5000 之间", { tone: "warn" });
      return;
    }
    if (!Number.isFinite(parsedDaily) || parsedDaily < 1 || parsedDaily > 20000) {
      toast.show("单日项目费用阈值须在 $1–$20000 之间", { tone: "warn" });
      return;
    }
    setSaving(true);
    const reply = await bridge.governanceSaveBudget(
      project.id,
      {
        enabled,
        maxConsecutiveFailures: Math.round(parsedFail),
        maxSessionCostUsd: Math.round(parsedSession * 100) / 100,
        maxDailyCostUsd: Math.round(parsedDaily * 100) / 100,
      },
      worktreeId,
    );
    setSaving(false);
    if (!reply.ok) {
      toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    onStateChange?.(reply.state);
    setSheetOpen(false);
    toast.show("已更新项目预算与重试熔断阈值");
  };

  return (
    <div className="flex flex-col gap-2 border-b border-border/60 bg-surface-1/60 px-3 py-2" data-governance-budget-guard>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5 text-micro tabular-nums">
          <span className={"pj-pill " + (alertLevel === "error" ? "pj-pill-error" : alertLevel === "warn" ? "pj-pill-warn" : "pj-pill-ok")}>
            {!policy.enabled
              ? "护栏已暂停"
              : breakerTripped
                ? `重试${BREAKER_LEVEL_LABELS.tripped}`
                : dailyOver || sessionOver
                  ? "费用触及阈值"
                  : `护栏${BREAKER_LEVEL_LABELS[breaker.level]}`}
          </span>
          {scopeLabel ? <span className="pj-pill pj-pill-neutral">{scopeLabel}</span> : null}
          <span className="text-muted-foreground">
            {`今日 $${spendStats.todayCostUsd.toFixed(2)} / $${policy.maxDailyCostUsd}`}
          </span>
          <span aria-hidden="true" className="text-muted-foreground">{"·"}</span>
          <span className="text-muted-foreground">
            {`近 24h 单会话峰值 $${spendStats.maxSessionCostUsd.toFixed(2)} / $${policy.maxSessionCostUsd}`}
          </span>
          <span aria-hidden="true" className="text-muted-foreground">{"·"}</span>
          <span className="text-muted-foreground">
            {`门禁连败 ${breaker.consecutiveFailures}/${breaker.threshold}`}
          </span>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          {onOpenGovernance ? (
            <Button variant="ghost" size="compact" onClick={onOpenGovernance}>
              {"门禁台账"}
            </Button>
          ) : null}
          {bridge?.governanceSaveBudget ? (
            <Button variant="secondary" size="compact" onClick={() => setSheetOpen(true)}>
              {"调整护栏"}
            </Button>
          ) : null}
        </div>
      </div>

      {policy.enabled && (breakerTripped || dailyOver || sessionOver) ? (
        <Banner
          tone="error"
          title={
            breakerTripped
              ? `连续失败熔断（${breaker.consecutiveFailures}/${breaker.threshold} 次）`
              : "项目 Agent 费用已触及软熔断阈值"
          }
        >
          <div className="flex flex-col gap-0.5 text-micro">
            {breakerTripped ? <span>{breaker.message}</span> : null}
            {dailyOver ? (
              <span>{`今日该项目估算费用 $${spendStats.todayCostUsd.toFixed(2)} 已达日上限 $${policy.maxDailyCostUsd}，建议收敛任务范围。`}</span>
            ) : null}
            {sessionOver ? (
              <span>{`单会话「${spendStats.maxSessionTitle}」估算费用 $${spendStats.maxSessionCostUsd.toFixed(2)} 已达上限 $${policy.maxSessionCostUsd}，建议新建干净上下文会话。`}</span>
            ) : null}
          </div>
        </Banner>
      ) : null}

      <Sheet
        open={sheetOpen}
        onOpenChange={setSheetOpen}
        title="AI 预算与重试熔断护栏"
        description="仅保存在 Helm 应用数据目录（不污染代码仓库）；超过阈值时提醒暂停外部 Agent 死循环重试。"
      >
        <Form onSubmit={() => void handleSave()} aria-label="保存预算与重试熔断阈值">
          <Switch
            label="启用该项目预算与连续失败熔断提醒"
            checked={enabled}
            onChange={setEnabled}
          />
          <TextField
            label="连续门禁失败熔断次数（1–20）"
            value={maxFailText}
            onChange={setMaxFailText}
            placeholder="3"
          />
          <div className="grid gap-3 sm:grid-cols-2">
            <TextField
              label="单会话费用预警阈值 (USD)"
              value={maxSessionText}
              onChange={setMaxSessionText}
              placeholder="15"
            />
            <TextField
              label="单日项目费用预警阈值 (USD)"
              value={maxDailyText}
              onChange={setMaxDailyText}
              placeholder="50"
            />
          </div>
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="ghost" onClick={() => setSheetOpen(false)}>{"取消"}</Button>
            <Button variant="primary" type="submit" loading={saving}>{"保存护栏阈值"}</Button>
          </div>
        </Form>
      </Sheet>
    </div>
  );
}
