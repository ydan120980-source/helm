import { useCallback, useEffect, useState } from "react";
import {
  IconChevronDown,
  IconEyeCheck,
  IconRefresh,
  IconShieldCheck,
  IconShieldLock,
} from "@tabler/icons-react";
import { Button, Segmented, Switch, toast } from "@ui/kit";
import {
  getProjectBridge,
  type CheckRunResult,
  type VisualGateMode,
  type VisualGatePolicy,
  type VisualRedlineRuleMeta,
} from "@ui/data";

export function VisualGateStrip({
  projectId,
  worktreeId = null,
  initialPolicy,
  initialRules = [],
  onPolicyChanged,
  onOpenCompare,
  compact = false,
  surface = "inset",
}: {
  projectId: string | null;
  worktreeId?: string | null;
  initialPolicy?: VisualGatePolicy | null;
  initialRules?: VisualRedlineRuleMeta[];
  onPolicyChanged?: () => Promise<void> | void;
  onOpenCompare?: () => void;
  compact?: boolean;
  surface?: "panel" | "inset";
}) {
  const bridge = getProjectBridge();
  const [policy, setPolicy] = useState<VisualGatePolicy>(
    initialPolicy ?? {
      mode: "advisory",
      stopHookEnabled: true,
      autoRecordLesson: true,
      disabledRules: [],
      ignorePaths: [],
    },
  );
  const [rules, setRules] = useState<VisualRedlineRuleMeta[]>(initialRules);
  const [scan, setScan] = useState<CheckRunResult | null>(null);
  const [saving, setSaving] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [rulesOpen, setRulesOpen] = useState(false);

  useEffect(() => {
    if (initialPolicy) setPolicy(initialPolicy);
  }, [initialPolicy]);

  useEffect(() => {
    if (initialRules.length > 0) setRules(initialRules);
  }, [initialRules]);

  const runScan = useCallback(async () => {
    if (!projectId || !bridge?.meshVisualGateGet) return;
    setScanning(true);
    try {
      const res = await bridge.meshVisualGateGet(projectId, { worktreeId, scan: true });
      if (res.ok) {
        setPolicy(res.policy);
        if (res.rules?.length) setRules(res.rules);
        setScan(res.scan ?? null);
      } else {
        toast.show("视觉红线扫描未能完成，请重试", { tone: "warn" });
      }
    } catch {
      toast.show("视觉红线扫描异常，请重试", { tone: "warn" });
    } finally {
      setScanning(false);
    }
  }, [bridge, projectId, worktreeId]);

  useEffect(() => {
    if (projectId && rules.length === 0) {
      void runScan();
    }
  }, [projectId, rules.length, runScan]);

  const updatePolicy = async (patch: {
    mode?: VisualGateMode;
    stopHookEnabled?: boolean;
    autoRecordLesson?: boolean;
    disabledRules?: string[];
  }) => {
    if (!projectId || !bridge?.meshVisualGateSet) return;
    setSaving(true);
    try {
      const res = await bridge.meshVisualGateSet(projectId, patch);
      if (res.ok) {
        setPolicy(res.policy);
        if (patch.mode !== undefined || patch.disabledRules !== undefined) {
          setScan(null);
        }
        toast.show(
          patch.mode !== undefined
            ? (res.policy.mode === "blocking"
              ? "视觉红线硬门禁已开启：回合结束命中低级 UI 错将直接拦截"
              : "已切换为视觉红线提示模式")
            : "已更新视觉红线门禁规则",
        );
        await onPolicyChanged?.();
      } else {
        toast.show("保存视觉红线策略失败", { tone: "warn" });
      }
    } catch {
      toast.show("保存视觉红线策略异常，请重试", { tone: "warn" });
    } finally {
      setSaving(false);
    }
  };

  const toggleRule = (ruleId: string, enabled: boolean) => {
    const next = enabled
      ? policy.disabledRules.filter(id => id !== ruleId)
      : Array.from(new Set([...policy.disabledRules, ruleId]));
    void updatePolicy({ disabledRules: next });
  };

  if (!projectId) return null;

  const isBlocking = policy.mode === "blocking";
  const enabledCount = Math.max(0, rules.length - policy.disabledRules.length);
  const diagCount = scan?.diagnostics?.length ?? 0;

  return (
    <section
      className="pj-vgate-card"
      data-visual-gate-strip
      data-surface={surface}
      data-mode={policy.mode}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          {isBlocking ? (
            <IconShieldLock size={15} className="pj-tone-ok shrink-0" aria-hidden="true" />
          ) : (
            <IconShieldCheck size={15} className="shrink-0 text-muted-foreground" aria-hidden="true" />
          )}
          <span className="text-caption font-semibold text-foreground">{"视觉红线硬门禁"}</span>
          {rules.length > 0 ? (
            <span className="text-micro text-muted-foreground tabular-nums">
              {`${enabledCount}/${rules.length} 条生效`}
            </span>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Segmented
            size="compact"
            value={policy.mode}
            onChange={v => void updatePolicy({ mode: v as VisualGateMode })}
            aria-label="切换视觉红线门禁模式"
            items={[
              { value: "advisory", label: "仅提示" },
              { value: "blocking", label: "硬拦截" },
            ]}
          />
          <Button
            variant="ghost"
            size="compact"
            leadingIcon={IconRefresh}
            loading={scanning}
            disabled={saving}
            onClick={() => void runScan()}
          >
            {"立即扫描"}
          </Button>
          {onOpenCompare ? (
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconEyeCheck}
              onClick={onOpenCompare}
            >
              {"体验对比台"}
            </Button>
          ) : null}
        </div>
      </div>

      {!compact ? (
        <div className="mt-2.5 flex flex-wrap items-center justify-between gap-3 border-t border-border/40 pt-2.5">
          <div className="flex flex-wrap items-center gap-4">
            {isBlocking ? (
              <label className="pj-vgate-switch-label text-micro text-foreground">
                <span>{"回合结束 Hook 拦截"}</span>
                <Switch
                  checked={policy.stopHookEnabled}
                  disabled={saving}
                  onChange={next => void updatePolicy({ stopHookEnabled: next })}
                  label="开启回合结束视觉红线 Hook 拦截"
                  labelHidden
                />
              </label>
            ) : (
              <span className="text-micro text-muted-foreground" data-visual-gate-hook-hint>
                {"回合结束 Hook 拦截（切至硬拦截后自动生效）"}
              </span>
            )}
            <label className="pj-vgate-switch-label text-micro text-foreground">
              <span>{"拦截自动入错题本"}</span>
              <Switch
                checked={policy.autoRecordLesson}
                disabled={saving}
                onChange={next => void updatePolicy({ autoRecordLesson: next })}
                label="拦截后自动沉淀入项目错题本"
                labelHidden
              />
            </label>
          </div>

          {rules.length > 0 ? (
            <button
              type="button"
              className="pj-vgate-toggle"
              aria-expanded={rulesOpen}
              onClick={() => setRulesOpen(v => !v)}
            >
              <span>{rulesOpen ? "收起规则清单" : `配置 ${rules.length} 条视觉红线`}</span>
              <IconChevronDown size={13} aria-hidden="true" />
            </button>
          ) : null}
        </div>
      ) : null}

      {scan ? (
        <div
          className="pj-vgate-scan-box mt-2 text-micro text-muted-foreground"
          data-visual-gate-scan-summary
        >
          <span className={scan.status === "fail" ? "font-medium text-destructive" : "text-foreground"}>
            {scan.summary}
          </span>
          {diagCount > 0 ? (
            <ul role="list" className="m-0 mt-1 flex list-none flex-col gap-0.5 p-0 font-mono text-micro">
              {scan.diagnostics.slice(0, 4).map((d, idx) => (
                <li key={idx} className="truncate">
                  {`${d.file ?? "<ui>"}:${d.line ?? 0} [${d.ruleId ?? "ui"}] ${d.message}`}
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : null}

      {rulesOpen && rules.length > 0 ? (
        <ul role="list" className="m-0 mt-2.5 flex list-none flex-col border-t border-border/40 pt-1.5 p-0" data-visual-gate-rules>
          {rules.map(rule => {
            const enabled = !policy.disabledRules.includes(rule.id);
            return (
              <li key={rule.id} className="pj-vgate-rule-row">
                <label className="pj-vgate-rule-label">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-caption font-medium text-foreground">{rule.title}</span>
                      <span className="kit-status-tag max-w-full truncate font-mono" title={rule.id}>{rule.id}</span>
                      {rule.blockingByDefault ? (
                        <span className="pj-pill pj-pill-warn">{"阻断级"}</span>
                      ) : null}
                    </div>
                    <p className="mt-0.5 text-micro text-muted-foreground">{rule.summary}</p>
                  </div>
                  <Switch
                    checked={enabled}
                    disabled={saving}
                    onChange={next => toggleRule(rule.id, next)}
                    label={`切换规则 ${rule.title}`}
                    labelHidden
                  />
                </label>
              </li>
            );
          })}
        </ul>
      ) : null}
    </section>
  );
}
