import { useEffect, useMemo, useRef, useState } from "react";
import {
  IconAdjustmentsHorizontal,
  IconAlertTriangle,
  IconArrowRight,
  IconCheck,
  IconCopy,
  IconGitBranch,
  IconLock,
  IconShieldCheck,
} from "@tabler/icons-react";
import {
  Banner,
  Button,
  CodeBlock,
  Collapse,
  Form,
  Select,
  Sheet,
  Switch,
  TextArea,
  TextField,
  toast,
} from "@ui/kit";
import {
  CONTRACT_STAGE_LABELS,
  GATE_STATUS_LABELS,
  getProjectBridge,
  governanceErrorMessage,
  type AcceptanceCriterion,
  type ContractStage,
  type GitState,
  type ProjectEntry,
  type ProjectGovernanceState,
  type ProjectOverview,
  type SessionRow,
} from "@ui/data";
import {
  cleanPlainText,
  getCheckDisplay,
  inferPathPresets,
  summarizeGovernanceState,
  summarizeHookStatus,
} from "./governance-copy";
import { buildSessionCleanHandoff, type ProjectHandoffContext } from "./agent-handoff";
import { AgentHandoffButton, AgentHandoffIconButton } from "./agent-handoff-ui";

const STAGE_OPTIONS: { value: ContractStage; label: string }[] = [
  { value: "specify", label: CONTRACT_STAGE_LABELS.specify },
  { value: "plan", label: CONTRACT_STAGE_LABELS.plan },
  { value: "implement", label: CONTRACT_STAGE_LABELS.implement },
  { value: "verify", label: CONTRACT_STAGE_LABELS.verify },
  { value: "ready", label: CONTRACT_STAGE_LABELS.ready },
];

export function formatDurationMs(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
}

export function formatRunWhen(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return `${d.getMonth() + 1}/${d.getDate()} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

export async function copyPlainText(text: string, okToast?: string): Promise<boolean> {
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

export function CopyActionButton({
  text,
  label,
  copiedLabel = "已复制",
  toastText,
  variant = "secondary",
  size = "compact",
}: {
  text: string;
  label: string;
  copiedLabel?: string;
  toastText?: string;
  variant?: "primary" | "secondary" | "ghost";
  size?: "default" | "compact";
}) {
  const [copied, setCopied] = useState(false);
  const timerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearTimeout(timerRef.current);
    };
  }, []);

  const handleCopy = async () => {
    clearTimeout(timerRef.current);
    const ok = await copyPlainText(text, toastText ?? `已复制：${label}`);
    if (!mountedRef.current) return;
    if (!ok) {
      toast.show("复制失败，请手动复制", { tone: "warn" });
      return;
    }
    setCopied(true);
    timerRef.current = setTimeout(() => {
      if (mountedRef.current) setCopied(false);
    }, 1600);
  };

  return (
    <span
      className="pj-gov-copy-wrap"
      data-copied={copied || undefined}
      data-variant={variant}
    >
      <Button
        variant={variant}
        size={size}
        leadingIcon={copied ? IconCheck : IconCopy}
        onClick={() => void handleCopy()}
      >
        {copied ? copiedLabel : label}
      </Button>
    </span>
  );
}

function toneToPillClass(tone: "ok" | "warn" | "error" | "neutral" | "running"): string {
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

export function GovernanceTopbarPill({
  state,
  running,
  active = false,
  onClick,
}: {
  state: ProjectGovernanceState | null;
  running: boolean;
  active?: boolean;
  onClick: () => void;
}) {
  if (!state && !running) return null;
  const summary = summarizeGovernanceState(state, running);
  const violationCount = state?.liveViolations.length ?? 0;
  const breakerTripped = state?.circuitBreaker?.level === "tripped";
  const pillClass = toneToPillClass(summary.tone);

  return (
    <button
      type="button"
      data-project-governance-pill
      data-active={active || undefined}
      className={`pj-pill pj-gov-top-pill ${pillClass} shrink-0 cursor-pointer tabular-nums`}
      onClick={onClick}
      title={`${summary.headline} — 点击打开「质量门禁」`}
    >
      {violationCount > 0 ? (
        <IconLock size={12} aria-hidden="true" />
      ) : breakerTripped || summary.tone === "error" ? (
        <IconAlertTriangle size={12} aria-hidden="true" />
      ) : (
        <IconShieldCheck size={12} aria-hidden="true" />
      )}
      <span>{summary.topbarLabel}</span>
    </button>
  );
}

export function GovernanceOverviewHint({
  state,
  running,
  onOpenGovernance,
}: {
  state: ProjectGovernanceState | null;
  running: boolean;
  onOpenGovernance: () => void;
}) {
  const bridge = getProjectBridge();
  if (!bridge?.governanceState) return null;
  const summary = summarizeGovernanceState(state, running);
  const latest = state?.latestRun ?? null;
  const hintTitle =
    !running && latest && latest.overallStatus === "partial" && state?.latestMatchesHead
      ? `已检 ${latest.coverage.passed}/${latest.coverage.applicable} 通过 · 缺工具`
      : summary.headline;
  return (
    <div className="pj-gov-hint" data-governance-overview-hint>
      <div className="flex min-w-0 flex-1 items-center gap-2">
        <span
          className="pj-status-dot"
          data-tone={summary.tone === "running" ? "warn" : summary.tone === "neutral" ? undefined : summary.tone}
          aria-hidden="true"
        />
        <span className="truncate text-caption font-medium text-foreground" title={hintTitle}>{hintTitle}</span>
        {latest ? (
          <span className="hidden shrink-0 font-mono text-micro text-muted-foreground tabular-nums sm:inline">
            {formatDurationMs(latest.durationMs)}
          </span>
        ) : null}
      </div>
      <Button variant="secondary" size="compact" leadingIcon={IconShieldCheck} onClick={onOpenGovernance}>
        {"质量门禁"}
      </Button>
    </div>
  );
}

export function GovernanceContractSheet({
  open,
  onOpenChange,
  project,
  worktreeId,
  state,
  git = null,
  overview = null,
  onStateChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  project: ProjectEntry;
  worktreeId: string | null;
  state: ProjectGovernanceState | null;
  git?: GitState | null;
  overview?: ProjectOverview | null;
  onStateChange: (next: ProjectGovernanceState) => void;
}) {
  const bridge = getProjectBridge();
  const contract = state?.contract ?? null;

  const [title, setTitle] = useState("");
  const [goal, setGoal] = useState("");
  const [stage, setStage] = useState<ContractStage>("implement");
  const [allowedText, setAllowedText] = useState("");
  const [forbiddenText, setForbiddenText] = useState("");
  const [acceptanceText, setAcceptanceText] = useState("");
  const [goalError, setGoalError] = useState("");
  const [saving, setSaving] = useState(false);

  const pathPresets = useMemo(() => inferPathPresets(git, overview), [git, overview]);

  useEffect(() => {
    if (!open) return;
    setTitle(contract?.title ?? "");
    setGoal(contract?.goal ?? "");
    setStage(contract?.stage ?? "implement");
    setAllowedText((contract?.allowedPaths ?? []).join("\n"));
    setForbiddenText((contract?.forbiddenPaths ?? []).join("\n"));
    setAcceptanceText((contract?.acceptance ?? []).map(a => a.text).join("\n"));
    setGoalError("");
  }, [open, contract]);

  const splitLines = (raw: string) => raw.split(/\r?\n/).map(s => s.trim()).filter(Boolean);

  const appendAllowedGlobs = (globs: string[]) => {
    const existing = new Set(splitLines(allowedText));
    for (const g of globs) existing.add(g);
    setAllowedText([...existing].join("\n"));
  };

  const handleSave = async () => {
    if (!bridge?.governanceSaveContract) return;
    if (!title.trim()) {
      toast.show("请先填写任务名称", { tone: "warn" });
      return;
    }
    if (!goal.trim()) {
      setGoalError("请简要填写本次要做什么或不改什么");
      toast.show("请填写任务目标后再保存", { tone: "warn" });
      return;
    }
    setGoalError("");
    setSaving(true);
    try {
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
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      onStateChange(reply.state);
      onOpenChange(false);
      toast.show("已保存本次任务范围与验收清单");
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setSaving(false);
    }
  };

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      title={contract ? "编辑本次任务范围" : "设定本次任务范围"}
      description="划定本轮修改的目标、允许改动目录与验收项。仅保存在 Helm 应用目录，不会在你的仓库中新增任何文件。"
      size="lg"
      scrollable
    >
      <Form onSubmit={() => void handleSave()} aria-label="保存任务范围">
        <div className="grid items-start gap-3 sm:grid-cols-2">
          <TextField label="任务名称" value={title} onChange={setTitle} placeholder="例如：优化项目工作台质量门禁页面" required />
          <div className="flex flex-col gap-1">
            <span className="pl-2.5 text-body text-muted-foreground">{"当前进度阶段"}</span>
            <Select aria-label="当前进度阶段" value={stage} onChange={v => setStage(v as ContractStage)} options={STAGE_OPTIONS} />
          </div>
        </div>
        <TextArea
          label="要做什么 / 不改什么（必填）"
          value={goal}
          onChange={v => {
            setGoal(v);
            if (goalError && v.trim()) setGoalError("");
          }}
          error={goalError || undefined}
          rows={3}
          fullWidth
          placeholder="简要写清本轮改动目标，避免 AI 顺手扩大修改范围…"
        />

        {pathPresets.length ? (
          <div className="flex flex-col gap-1.5">
            <span className="text-micro font-medium text-muted-foreground">{"一键填入允许修改目录（可多选叠加）"}</span>
            <div className="flex flex-wrap gap-1.5">
              {pathPresets.map(preset => (
                <button
                  key={preset.id}
                  type="button"
                  className="pj-pill pj-pill-neutral cursor-pointer"
                  onClick={() => appendAllowedGlobs(preset.globs)}
                  title={`填入：${preset.globs.join("、")}`}
                >
                  {`+ ${preset.label}`}
                </button>
              ))}
            </div>
          </div>
        ) : null}

        <div className="grid items-start gap-3 sm:grid-cols-2">
          <TextArea
            label="允许修改路径（留空不限）"
            value={allowedText}
            onChange={setAllowedText}
            rows={4}
            mono
            fullWidth
            placeholder={"ui/src/pages/projects/**\ncrates/helm-governance/**"}
          />
          <TextArea
            label="额外禁止路径（每行一条）"
            value={forbiddenText}
            onChange={setForbiddenText}
            rows={4}
            mono
            fullWidth
            placeholder={"src/**\npackage.json"}
          />
        </div>
        <TextArea
          label="验收清单（每行一条，保存后可直接勾选）"
          value={acceptanceText}
          onChange={setAcceptanceText}
          rows={4}
          fullWidth
          placeholder={"快速自检与提交前检查全部通过\n浅色与深色模式排版均无遮挡"}
        />
        <div className="flex justify-end gap-2 pt-2">
          <Button variant="ghost" onClick={() => onOpenChange(false)}>{"取消"}</Button>
          <Button variant="primary" type="submit" loading={saving}>{"保存任务范围"}</Button>
        </div>
      </Form>
    </Sheet>
  );
}

export function GovernancePolicySheet({
  open,
  onOpenChange,
  project,
  worktreeId,
  state,
  onStateChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  project: ProjectEntry;
  worktreeId: string | null;
  state: ProjectGovernanceState | null;
  onStateChange: (next: ProjectGovernanceState) => void;
}) {
  const bridge = getProjectBridge();
  const policy = state?.policy ?? null;

  const [protectedText, setProtectedText] = useState("");
  const [allowProtected, setAllowProtected] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!open || !policy) return;
    setProtectedText(policy.protectedPaths.join("\n"));
    setAllowProtected(policy.allowProtectedEdits);
  }, [open, policy]);

  const handleSave = async () => {
    if (!bridge?.governanceSavePolicy || !policy) return;
    setSaving(true);
    try {
      const lines = protectedText.split(/\r?\n/).map(s => s.trim()).filter(Boolean);
      const reply = await bridge.governanceSavePolicy(
        project.id,
        {
          version: policy.version || 1,
          protectedPaths: lines,
          allowProtectedEdits: allowProtected,
          maxDiagnosticsInPrompt: policy.maxDiagnosticsInPrompt || 25,
        },
        worktreeId,
      );
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      onStateChange(reply.state);
      onOpenChange(false);
      toast.show("已更新受保护文件清单 (.helm/policy.json)");
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setSaving(false);
    }
  };

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      title="受保护文件清单 (.helm/policy.json)"
      description="修改这些关键规则、CI 或白名单文件时，质量门禁会自动拦截，防止 AI 绕过检查规则。"
      size="lg"
    >
      <Form onSubmit={() => void handleSave()} aria-label="保存受保护文件清单">
        <TextArea
          label="受保护文件路径（每行一条相对路径或通配符）"
          value={protectedText}
          onChange={setProtectedText}
          rows={6}
          mono
          fullWidth
        />
        <Switch
          label="本次临时允许修改受保护文件（确认属于人工授权改动时再开启）"
          checked={allowProtected}
          onChange={setAllowProtected}
        />
        <div className="flex justify-end gap-2 pt-2">
          <Button variant="ghost" onClick={() => onOpenChange(false)}>{"取消"}</Button>
          <Button variant="primary" type="submit" loading={saving}>{"保存到仓库策略"}</Button>
        </div>
      </Form>
    </Sheet>
  );
}

export function GovernanceHooksSheet({
  open,
  onOpenChange,
  project,
  worktreeId,
  state,
  onStateChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  project: ProjectEntry;
  worktreeId: string | null;
  state: ProjectGovernanceState | null;
  onStateChange: (next: ProjectGovernanceState) => void;
}) {
  const bridge = getProjectBridge();
  const hooks = state?.hooks ?? null;
  const hookSummary = summarizeHookStatus(hooks);

  const [overwriteHooks, setOverwriteHooks] = useState(false);
  const [syncing, setSyncing] = useState(false);

  useEffect(() => {
    if (open) setOverwriteHooks(false);
  }, [open]);

  const handleSync = async () => {
    if (!bridge?.governanceSyncHooks || !hooks) return;
    setSyncing(true);
    try {
      const reply = await bridge.governanceSyncHooks(project.id, {
        worktreeId,
        overwrite: overwriteHooks,
        runInstall: hooks.lefthookInstalled,
      });
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      onStateChange(reply.state);
      toast.show(reply.result.message, {
        tone: reply.result.wroteConfig && (!reply.result.ranInstall || reply.result.installOk) ? undefined : "warn",
      });
      if (reply.result.wroteConfig) {
        onOpenChange(false);
      }
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setSyncing(false);
    }
  };

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      title="终端提交自动把关 (Git Hooks / Lefthook)"
      description="同步后，即使在终端或 Claude / Codex 中直接执行 git commit，也会自动拦截受保护路径改动与基础违规。"
      size="lg"
      scrollable
    >
      {hooks ? (
        <div className="flex flex-col gap-3">
          <Banner
            tone={hooks.state === "synced" ? "info" : "warn"}
            title={`当前状态：${hookSummary.label}`}
            action={
              !hooks.lefthookInstalled ? (
                <CopyActionButton
                  text="winget install EvilMartians.Lefthook"
                  label="复制安装命令"
                  toastText="已复制：winget install EvilMartians.Lefthook"
                />
              ) : undefined
            }
          >
            {cleanPlainText(hooks.summary)}
            {hooks.lefthookVersion ? `（本机 Lefthook：${hooks.lefthookVersion}）` : ""}
          </Banner>

          <div className="flex flex-col gap-1.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-micro font-semibold text-muted-foreground">{"将写入仓库的 lefthook.yml 预览"}</span>
              <CopyActionButton text={hooks.previewYaml} label="复制 YAML" variant="secondary" />
            </div>
            <CodeBlock text={hooks.previewYaml} aria-label="lefthook.yml 配置预览" />
          </div>

          {hooks.configExists && !hooks.managedByHelm ? (
            <Switch
              label={`覆盖仓库已有的自定义配置（${hooks.configPath ?? "lefthook.yml"}）`}
              checked={overwriteHooks}
              onChange={setOverwriteHooks}
            />
          ) : null}

          <div className="flex justify-end gap-2 pt-1">
            <Button variant="ghost" onClick={() => onOpenChange(false)}>{"取消"}</Button>
            <Button
              variant="primary"
              leadingIcon={IconGitBranch}
              loading={syncing}
              disabled={hooks.configExists && !hooks.managedByHelm && !overwriteHooks}
              onClick={() => void handleSync()}
            >
              {hooks.lefthookInstalled ? "写入并激活 Git 钩子" : "先写入 lefthook.yml"}
            </Button>
          </div>
        </div>
      ) : null}
    </Sheet>
  );
}

export function GovernanceBudgetSheet({
  open,
  onOpenChange,
  project,
  worktreeId,
  state,
  onStateChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  project: ProjectEntry;
  worktreeId: string | null;
  state: ProjectGovernanceState | null;
  onStateChange?: (next: ProjectGovernanceState) => void;
}) {
  const bridge = getProjectBridge();
  const policy = state?.budgetPolicy ?? null;

  const [enabled, setEnabled] = useState(true);
  const [maxFailText, setMaxFailText] = useState("3");
  const [maxSessionText, setMaxSessionText] = useState("15");
  const [maxDailyText, setMaxDailyText] = useState("50");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!open || !policy) return;
    setEnabled(policy.enabled);
    setMaxFailText(String(policy.maxConsecutiveFailures));
    setMaxSessionText(String(policy.maxSessionCostUsd));
    setMaxDailyText(String(policy.maxDailyCostUsd));
  }, [open, policy]);

  const handleSave = async () => {
    if (!bridge?.governanceSaveBudget) return;
    const parsedFail = Number(maxFailText.trim());
    const parsedSession = Number(maxSessionText.trim());
    const parsedDaily = Number(maxDailyText.trim());
    if (!Number.isFinite(parsedFail) || parsedFail < 1 || parsedFail > 20) {
      toast.show("连续失败提醒次数须为 1–20 的数字", { tone: "warn" });
      return;
    }
    if (!Number.isFinite(parsedSession) || parsedSession < 0.5 || parsedSession > 5000) {
      toast.show("单会话提醒线须在 $0.5–$5000 之间", { tone: "warn" });
      return;
    }
    if (!Number.isFinite(parsedDaily) || parsedDaily < 1 || parsedDaily > 20000) {
      toast.show("单日估算提醒线须在 $1–$20000 之间", { tone: "warn" });
      return;
    }
    setSaving(true);
    try {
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
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      onStateChange?.(reply.state);
      onOpenChange(false);
      toast.show("已更新 AI 防失控护栏设置");
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setSaving(false);
    }
  };

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      title="AI 防失控护栏设置"
      description="仅保存在 Helm 本地目录，不会改写代码仓库。费用按 API 等价估算计算（订阅套餐不会额外扣费），用于提醒超长上下文或 AI 陷入死循环重试。"
    >
      <Form onSubmit={() => void handleSave()} aria-label="保存 AI 防失控护栏">
        <Switch
          label="开启单会话超额提醒与连续失败熔断"
          checked={enabled}
          onChange={setEnabled}
        />
        <TextField
          label="门禁连续失败几次后提醒暂停重试（1–20）"
          value={maxFailText}
          onChange={setMaxFailText}
          placeholder="3"
        />
        <div className="grid gap-3 sm:grid-cols-2">
          <TextField
            label="单会话 API 等价估算提醒线 (USD)"
            value={maxSessionText}
            onChange={setMaxSessionText}
            placeholder="15"
          />
          <TextField
            label="单日项目 API 等价估算提醒线 (USD)"
            value={maxDailyText}
            onChange={setMaxDailyText}
            placeholder="50"
          />
        </div>
        <div className="flex justify-end gap-2 pt-2">
          <Button variant="ghost" onClick={() => onOpenChange(false)}>{"取消"}</Button>
          <Button variant="primary" type="submit" loading={saving}>{"保存设置"}</Button>
        </div>
      </Form>
    </Sheet>
  );
}

export function GovernancePrEvidenceBanner({
  state,
  headBranch = null,
  onInsertSummary,
  onOpenGovernance,
}: {
  state: ProjectGovernanceState | null;
  headBranch?: string | null;
  onInsertSummary: (markdown: string) => void;
  onOpenGovernance?: () => void;
}) {
  if (!state) return null;
  const latest = state.latestRun ?? null;
  const violations = state.liveViolations;
  const branchMismatch = Boolean(state.branch && headBranch && state.branch !== headBranch);
  const summary = summarizeGovernanceState(state, false);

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
        "### Helm 本地质量门禁记录",
        `- **HEAD 提交**: \`${latest.headSha ?? "unborn"}\`（分支 \`${latest.branch ?? state.branch ?? "detached"}\` · ${state.latestMatchesHead ? "匹配当前工作区" : "注意：运行后工作区已有新改动"}）`,
        `- **检查结论**: ${summary.headline}${latest.coverage.missing > 0 ? `（另有 ${latest.coverage.missing} 项缺工具未检）` : ""}`,
        ...(state.contract ? [`- **任务范围**: \`${state.contract.taskId}\` — ${state.contract.title}（摘要 \`${state.contract.contractDigest.slice(0, 12)}\`）`] : []),
        `- **检查明细**: ${latest.checks.map(c => `${getCheckDisplay(c.id, c.name, c.layer).title}=${GATE_STATUS_LABELS[c.status]}`).join("；")}`,
      ].join("\n")
    : `### Helm 本地质量门禁\n- 当前 HEAD \`${sha}\` 尚未运行本地检查。`;

  return (
    <Banner
      tone={tone}
      title={
        branchMismatch
          ? `分支不一致：当前门禁结果来自 ${state.branch}，PR 源分支为 ${headBranch}`
          : violations.length > 0
            ? `合并前拦截：${violations.length} 处受保护文件或越界改动`
            : latest
              ? `合并前检查 (${latest.headSha?.slice(0, 7) ?? "HEAD"})：${summary.headline}`
              : `当前分支 (${sha}) 尚未运行质量门禁`
      }
      action={
        <div className="flex shrink-0 items-center gap-1.5">
          {onOpenGovernance && (!latest || !state.latestMatchesHead || violations.length > 0 || latest.overallStatus === "fail" || latest.overallStatus === "blocked") ? (
            <Button variant="ghost" size="compact" leadingIcon={IconShieldCheck} onClick={onOpenGovernance}>
              {"去质量门禁"}
            </Button>
          ) : null}
          <Button
            variant="secondary"
            size="compact"
            leadingIcon={IconCheck}
            disabled={branchMismatch}
            onClick={() => onInsertSummary(summaryMd)}
          >
            {"附入 PR 说明"}
          </Button>
        </div>
      }
    >
      {branchMismatch
        ? `为避免把其他分支的提交记录附入 PR，请先切换到 ${headBranch} 对应的工作副本重新检查，或将源分支改为 ${state.branch}。`
        : violations.length > 0
          ? `涉及文件：${violations.slice(0, 4).map(v => v.path).join("、")}。请确认是否属于人工明确授权的改动。`
          : latest && !state.latestMatchesHead
            ? "最近一次检查后代码已有新变动，建议先去「质量门禁」重跑提交前检查。"
            : latest?.overallStatus === "partial"
              ? `当前已检项均通过；另有 ${latest.coverage.missing} 项因本机未装工具未运行，不代表全量通过。`
              : "点击右侧按钮可把精确提交 SHA 与检查结果自动附入 PR 说明。"}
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
  git = null,
  overview = null,
  worktreeId,
  state,
  sessions,
  scopeLabel,
  onStateChange,
  onOpenGovernance,
}: {
  project: ProjectEntry;
  git?: GitState | null;
  overview?: ProjectOverview | null;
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

  const spendStats = useMemo(() => {
    const today = localTodayKey();
    const recentCutoffMs = Date.now() - 24 * 60 * 60 * 1000;
    let todayCostUsd = 0;
    let maxRecentSessionCostUsd = 0;
    let maxRecentSessionTitle = "";
    let maxRecentSession: SessionRow | null = null;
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
        maxRecentSession = s;
      }
    }
    return {
      todayCostUsd,
      maxSessionCostUsd: maxRecentSessionCostUsd,
      maxSessionTitle: maxRecentSessionTitle,
      maxSession: maxRecentSession,
    };
  }, [sessions]);

  const handoffCtx: ProjectHandoffContext = useMemo(
    () => ({
      project,
      git,
      overview,
      governance: state,
    }),
    [project, git, overview, state],
  );

  if (!state || !policy || !breaker) return null;

  const sessionOver = policy.enabled && spendStats.maxSessionCostUsd >= policy.maxSessionCostUsd;
  const dailyOver = policy.enabled && spendStats.todayCostUsd >= policy.maxDailyCostUsd;
  const breakerTripped = breaker.level === "tripped";
  const breakerWarn = breaker.level === "warn";

  const statusTone: "ok" | "warn" | "error" | "neutral" = !policy.enabled
    ? "neutral"
    : breakerTripped
      ? "error"
      : dailyOver || sessionOver || breakerWarn
        ? "warn"
        : "ok";

  const statusText = !policy.enabled
    ? "已关闭"
    : breakerTripped
      ? "连败熔断"
      : dailyOver
        ? "今日偏高"
        : sessionOver
          ? "单会话偏长"
          : breakerWarn
            ? "连败预警"
            : "正常";

  const showNotice = Boolean(policy.enabled && (breakerTripped || dailyOver || sessionOver));

  return (
    <div className="pj-guard-strip" data-governance-budget-guard>
      <div className="pj-guard-head">
        <div className="flex min-w-0 flex-1 items-center gap-1.5">
          <span
            className="pj-status-dot"
            data-tone={statusTone === "neutral" ? undefined : statusTone}
            aria-hidden="true"
          />
          <span className="truncate text-caption font-medium text-foreground">{"AI 防失控护栏"}</span>
          <span className={`pj-pill ${toneToPillClass(statusTone)} shrink-0`}>{statusText}</span>
          {scopeLabel ? <span className="pj-pill pj-pill-neutral shrink-0" title={scopeLabel}>{scopeLabel}</span> : null}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {!showNotice ? (
            <AgentHandoffIconButton
              label="生成新开干净会话交接单（可预览精简 / 完整版）"
              mode="preview"
              handoffTag="session-guard-handoff"
              getPack={() =>
                buildSessionCleanHandoff(handoffCtx, {
                  focusSession: spendStats.maxSession,
                  focusSessionTitle: spendStats.maxSessionTitle || undefined,
                  todayCostUsd: spendStats.todayCostUsd,
                  maxSessionCostUsd: spendStats.maxSessionCostUsd,
                  scopeLabel,
                })
              }
            />
          ) : null}
          {onOpenGovernance ? (
            <Button variant="secondary" size="compact" leadingIcon={IconArrowRight} onClick={onOpenGovernance}>
              {"前往门禁"}
            </Button>
          ) : null}
          {bridge?.governanceSaveBudget ? (
            <Button variant="secondary" size="compact" leadingIcon={IconAdjustmentsHorizontal} onClick={() => setSheetOpen(true)}>
              {"调整阈值"}
            </Button>
          ) : null}
        </div>
      </div>

      <div className="pj-guard-metrics">
        <div className="pj-guard-metric">
          <span className="text-micro text-muted-foreground">{"今日估算"}</span>
          <span className={"font-mono text-caption tabular-nums " + (dailyOver ? "pj-tone-warn font-semibold" : "text-foreground")}>
            {`$${spendStats.todayCostUsd.toFixed(2)}`}
            <span className="text-micro font-normal text-muted-foreground">{`/$${policy.maxDailyCostUsd}`}</span>
          </span>
        </div>
        <div className="pj-guard-metric">
          <span className="text-micro text-muted-foreground">{"24h 单会话峰值"}</span>
          <span className={"font-mono text-caption tabular-nums " + (sessionOver ? "pj-tone-warn font-semibold" : "text-foreground")}>
            {`$${spendStats.maxSessionCostUsd.toFixed(2)}`}
            <span className="text-micro font-normal text-muted-foreground">{`/$${policy.maxSessionCostUsd}`}</span>
          </span>
        </div>
        <div className="pj-guard-metric">
          <span className="text-micro text-muted-foreground">{"门禁连败"}</span>
          <span className={"font-mono text-caption tabular-nums " + (breakerTripped ? "pj-tone-error font-semibold" : breakerWarn ? "pj-tone-warn font-semibold" : "text-foreground")}>
            {`${breaker.consecutiveFailures}`}
            <span className="text-micro font-normal text-muted-foreground">{`/${breaker.threshold} 次`}</span>
          </span>
        </div>
      </div>

      <Collapse open={showNotice} id={`pj-guard-notice-${project.id}`} aria-label="AI 防失控护栏提醒">
        <div className="pj-guard-notice" data-tone={breakerTripped ? "error" : "warn"}>
          <div className="w-full min-w-0 text-micro leading-relaxed">
            {breakerTripped ? (
              <span>{`已连续 ${breaker.consecutiveFailures} 次未通过质量门禁，建议暂停自动重试并人工核查根因。`}</span>
            ) : dailyOver ? (
              <span>{`今日 API 等价估算 $${spendStats.todayCostUsd.toFixed(2)} 已超出日提醒线 $${policy.maxDailyCostUsd}（订阅套餐不额外扣费），建议收敛任务范围或调高阈值。`}</span>
            ) : (
              <span>{`近 24h 会话「${spendStats.maxSessionTitle}」估算 $${spendStats.maxSessionCostUsd.toFixed(2)} 超出提醒线 $${policy.maxSessionCostUsd}（API 等价估算），可新开干净上下文或调高阈值。`}</span>
            )}
          </div>
          <div className="flex w-full flex-wrap items-center justify-end gap-1.5">
            <AgentHandoffButton
              variant="secondary"
              label="新会话交接单"
              copiedLabel="已复制"
              withPreview
              previewIconOnly
              handoffTag="session-guard-notice"
              getPack={() =>
                buildSessionCleanHandoff(handoffCtx, {
                  focusSession: spendStats.maxSession,
                  focusSessionTitle: spendStats.maxSessionTitle || undefined,
                  todayCostUsd: spendStats.todayCostUsd,
                  maxSessionCostUsd: spendStats.maxSessionCostUsd,
                  scopeLabel,
                })
              }
            />
            {breakerTripped && onOpenGovernance ? (
              <Button variant="secondary" size="compact" leadingIcon={IconArrowRight} onClick={onOpenGovernance}>
                {"看门禁"}
              </Button>
            ) : bridge?.governanceSaveBudget ? (
              <Button variant="secondary" size="compact" onClick={() => setSheetOpen(true)}>
                {"调高阈值"}
              </Button>
            ) : null}
          </div>
        </div>
      </Collapse>

      <GovernanceBudgetSheet
        open={sheetOpen}
        onOpenChange={setSheetOpen}
        project={project}
        worktreeId={worktreeId}
        state={state}
        onStateChange={onStateChange}
      />
    </div>
  );
}
