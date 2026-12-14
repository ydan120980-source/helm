import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  IconGitBranch,
  IconPlayerPlay,
  IconPlayerStop,
  IconPlus,
  IconRefresh,
} from "@tabler/icons-react";
import {
  Banner,
  Button,
  Collapse,
  EmptyState,
  IconButton,
  Segmented,
  Select,
  StackBar,
  TabPanel,
  toast,
  type ChartTone,
} from "@ui/kit";
import {
  getProjectBridge,
  governanceErrorMessage,
  useSessionsHost,
  type CheckRunResult,
  type EvidenceLedgerEntry,
  type FileProvenanceEntry,
  type FileProvenanceHit,
  type GateTier,
  type GitState,
  type ProjectCollaborationState,
  type ProjectEntry,
  type ProjectGovernanceState,
  type ProjectOverview,
  type ProtectedViolation,
  type SessionRow,
  type ToolDoctorEntry,
} from "@ui/data";
import { appShell } from "../../app-store";
import {
  TIER_META,
  TIER_ORDER,
  buildInstallAllCommand,
  cleanPlainText,
  extractInstallHint,
  formatRunFreshness,
  summarizeGovernanceState,
  summarizeHookStatus,
  summarizeToolReadiness,
  tierReadinessCounts,
} from "./governance-copy";
import {
  CopyActionButton,
  GovernanceBudgetSheet,
  GovernanceContractSheet,
  GovernanceHooksSheet,
  GovernancePolicySheet,
  formatDurationMs,
  formatRunWhen,
} from "./governance-panels";
import {
  GovernanceIssueDrawer,
  type GovernanceDrawerTarget,
} from "./governance-detail-sheet";
import {
  GovernanceChecksView,
  GovernanceRulesView,
  GovernanceToolsView,
} from "./governance-tab-views";
import {
  buildGovernanceBreakerHandoff,
  buildGovernanceRunHandoff,
  buildGovernanceToolGapHandoff,
  type ProjectHandoffContext,
} from "./agent-handoff";
import { AgentHandoffButton } from "./agent-handoff-ui";

type GovSubView = "checks" | "rules" | "tools";

export function GovernanceTab({
  active = true,
  project,
  git = null,
  overview = null,
  collaboration = null,
  worktreeId = null,
  state,
  loading,
  error = null,
  running,
  onRun,
  onCancel,
  onRefresh,
  onStateChange,
  onGitChanged,
  onOpenDoc,
  onOpenFile,
}: {
  active?: boolean;
  project: ProjectEntry;
  git?: GitState | null;
  overview?: ProjectOverview | null;
  collaboration?: ProjectCollaborationState | null;
  worktreeId?: string | null;
  state: ProjectGovernanceState | null;
  loading: boolean;
  error?: string | null;
  running: boolean;
  onRun: (tier: GateTier) => void;
  onCancel: () => void;
  onRefresh: () => void;
  onStateChange: (next: ProjectGovernanceState) => void;
  onGitChanged?: () => void;
  onOpenDoc: (relPath: string) => void;
  onOpenFile: (appId: string, relPath: string, line?: number | null) => void;
}) {
  const bridge = getProjectBridge();
  const sessionsHost = useSessionsHost(active);
  const supported = Boolean(bridge?.governanceState && bridge?.governanceRun);

  const [subView, setSubView] = useState<GovSubView>("checks");
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
  const [runningTier, setRunningTier] = useState<GateTier | null>(null);
  const [expandedChecks, setExpandedChecks] = useState<Set<string>>(() => new Set());
  const [drawerTarget, setDrawerTarget] = useState<GovernanceDrawerTarget | null>(null);

  const [traceByPath, setTraceByPath] = useState<Record<string, FileProvenanceEntry>>({});
  const [traceLoading, setTraceLoading] = useState(false);
  const [rerunningCheckIds, setRerunningCheckIds] = useState<Set<string>>(() => new Set());
  const [approvingPaths, setApprovingPaths] = useState<Set<string>>(() => new Set());
  const [revokingApprovalIds, setRevokingApprovalIds] = useState<Set<string>>(() => new Set());
  const [ignoringToolIds, setIgnoringToolIds] = useState<Set<string>>(() => new Set());

  const [contractSheetOpen, setContractSheetOpen] = useState(false);
  const [policySheetOpen, setPolicySheetOpen] = useState(false);
  const [hooksSheetOpen, setHooksSheetOpen] = useState(false);
  const [budgetSheetOpen, setBudgetSheetOpen] = useState(false);
  const [creatingReview, setCreatingReview] = useState(false);
  const [clearingContract, setClearingContract] = useState(false);

  const stateRef = useRef(state);
  stateRef.current = state;
  const acceptanceBusyRef = useRef(false);
  const mutationSeqRef = useRef(0);
  const lastAppliedMutationSeqRef = useRef(0);
  const inFlightMutationsRef = useRef(0);
  const hadConcurrentMutationRef = useRef(false);
  const traceSeqRef = useRef(0);
  const lastTraceKeyRef = useRef("");
  const panel2Ref = useRef<HTMLElement>(null);

  const jumpToSubView = (next: GovSubView) => {
    toast.dismiss();
    setSubView(next);
    const reduced =
      document.body.getAttribute("data-motion") === "off" ||
      window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    window.requestAnimationFrame(() => {
      panel2Ref.current?.scrollIntoView({
        block: "nearest",
        behavior: reduced ? "instant" : "smooth",
      });
    });
  };

  useEffect(() => {
    setSelectedRunId(null);
    setExpandedChecks(new Set());
    setDrawerTarget(null);
    setTraceByPath({});
    lastTraceKeyRef.current = "";
  }, [project.id, worktreeId]);

  useEffect(() => {
    if (!running) setRunningTier(null);
  }, [running]);

  const recentRuns = state?.recentRuns ?? [];
  const inspectedRun: EvidenceLedgerEntry | null = useMemo(() => {
    if (!state) return null;
    if (selectedRunId) {
      const found = recentRuns.find(r => r.runId === selectedRunId);
      if (found) return found;
    }
    return state.latestRun ?? null;
  }, [state, recentRuns, selectedRunId]);

  const isViewingHistory = Boolean(
    inspectedRun && state?.latestRun && inspectedRun.runId !== state.latestRun.runId,
  );

  const doctorToolsById = useMemo(() => {
    const map = new Map<string, ToolDoctorEntry>();
    for (const t of state?.doctor?.tools ?? []) {
      map.set(t.id, t);
    }
    return map;
  }, [state?.doctor?.tools]);

  const summary = useMemo(
    () => summarizeGovernanceState(state, running, inspectedRun, error),
    [state, running, inspectedRun, error],
  );
  const hookSummary = useMemo(() => summarizeHookStatus(state?.hooks), [state?.hooks]);

  const ignoredTools = state?.ignoredTools ?? [];
  const ignoredSet = useMemo(() => new Set(ignoredTools), [ignoredTools]);

  const groupedChecks = useMemo(() => {
    const checks = inspectedRun?.checks ?? [];
    const issues: CheckRunResult[] = [];
    const passed: CheckRunResult[] = [];
    const missing: CheckRunResult[] = [];
    for (const c of checks) {
      if (c.status === "fail" || c.status === "blocked") issues.push(c);
      else if (c.status === "not_run") {
        if (isViewingHistory || !ignoredSet.has(c.id)) missing.push(c);
      } else {
        passed.push(c);
      }
    }
    return { issues, passed, missing };
  }, [inspectedRun, ignoredSet, isViewingHistory]);

  const applicableTools = useMemo(
    () => (state?.doctor?.tools ?? []).filter(t => t.applicable),
    [state?.doctor?.tools],
  );
  const missingDoctorTools = useMemo(
    () => applicableTools.filter(t => t.id !== "lefthook" && !t.installed && !ignoredSet.has(t.id)),
    [applicableTools, ignoredSet],
  );
  const toolReadiness = useMemo(
    () => summarizeToolReadiness(state?.doctor, ignoredTools),
    [state?.doctor, ignoredTools],
  );

  // Automatic silent background session provenance tracing for pending violations & failed diagnostic files.
  const tracePaths = useMemo(() => {
    const paths = new Set<string>();
    for (const v of state?.liveViolations ?? []) paths.add(v.path);
    for (const a of state?.approvedViolations ?? []) paths.add(a.path);
    for (const c of inspectedRun?.checks ?? []) {
      if (c.status === "fail" || c.status === "blocked") {
        for (const d of c.diagnostics) {
          if (d.file) paths.add(d.file);
        }
      }
    }
    return [...paths].slice(0, 20);
  }, [state?.liveViolations, state?.approvedViolations, inspectedRun]);

  const traceKey = tracePaths.length
    ? `${project.id}|${worktreeId ?? ""}|${state?.dirtyFingerprint ?? ""}|${tracePaths.join(",")}`
    : "";

  useEffect(() => {
    if (!active || !bridge?.governanceTraceFiles || !traceKey) return;
    if (lastTraceKeyRef.current === traceKey) return;
    lastTraceKeyRef.current = traceKey;
    const seq = ++traceSeqRef.current;
    setTraceLoading(true);
    void bridge
      .governanceTraceFiles(project.id, tracePaths, worktreeId)
      .then(reply => {
        if (traceSeqRef.current !== seq) return;
        setTraceLoading(false);
        if (reply.ok) {
          setTraceByPath(reply.files);
        }
      })
      .catch(() => {
        if (traceSeqRef.current === seq) setTraceLoading(false);
      });
  }, [active, bridge, project.id, worktreeId, traceKey, tracePaths]);

  const handleJumpSessionHit = useCallback(
    (hit: FileProvenanceHit) => {
      const model = sessionsHost.get();
      const all = (model.all?.sessions ?? model.list?.sessions ?? []) as SessionRow[];
      const matched =
        all.find(s => s.key === hit.sessionKey) ??
        all.find(s => s.agent === hit.agent && s.id === hit.sessionId);
      const targetRow = matched ?? {
        key: hit.sessionKey,
        agent: hit.agent,
        entries: [],
        models: [],
        start: hit.at ?? "",
        end: hit.sessionEnd ?? hit.at ?? "",
        id: hit.sessionId,
        cwd: stateRef.current?.worktreePath ?? project.root,
        title: hit.sessionTitle ?? hit.sessionId,
        project: project.name,
        resumable: false,
        days: [],
      };
      sessionsHost.read({
        ...targetRow,
        file: hit.matchedPath,
        itemIndex: hit.itemIndex,
        turn: hit.turnNumber,
      });
      appShell.navigate("sessions");
    },
    [sessionsHost, project.root],
  );
  const activeWorktree = useMemo(
    () =>
      git?.worktrees?.find(w => w.id === (worktreeId ?? git?.activeWorktreeId)) ??
      git?.worktrees?.[0] ??
      null,
    [git, worktreeId],
  );
  const handoffCtx: ProjectHandoffContext = useMemo(
    () => ({
      project,
      git,
      worktree: activeWorktree,
      overview,
      governance: state,
    }),
    [project, git, activeWorktree, overview, state],
  );

  const missingToolsInRun = useMemo(() => {
    const list: ToolDoctorEntry[] = [];
    for (const c of groupedChecks.missing) {
      const tool = doctorToolsById.get(c.id);
      if (tool) list.push(tool);
    }
    return list;
  }, [groupedChecks.missing, doctorToolsById]);

  const installAllMissingCmd = useMemo(
    () => buildInstallAllCommand(missingDoctorTools),
    [missingDoctorTools],
  );
  const installMissingInRunCmd = useMemo(() => {
    const activeMissingTools = missingToolsInRun.filter(t => !ignoredSet.has(t.id));
    const fromDoctor = buildInstallAllCommand(activeMissingTools);
    if (fromDoctor) return fromDoctor;
    const hints = groupedChecks.missing
      .filter(c => !ignoredSet.has(c.id))
      .map(c => extractInstallHint(c, doctorToolsById.get(c.id)))
      .filter((h): h is string => Boolean(h));
    return [...new Set(hints)].join("\n");
  }, [missingToolsInRun, groupedChecks.missing, doctorToolsById, ignoredSet]);

  const toolsByGroup = useMemo(() => {
    const quick = applicableTools.filter(t => t.tier === "quick" && t.id !== "lefthook");
    const preCommit = applicableTools.filter(t => t.tier === "pre_commit");
    const full = applicableTools.filter(t => t.tier === "full");
    const gitHooks = applicableTools.filter(t => t.id === "lefthook");
    return [
      { key: "quick", title: "快速自检工具", subtitle: "每次改完几秒跑完，不触发编译（与内置 2 项守卫合并计入快速自检）", items: quick },
      { key: "pre_commit", title: "提交前类型与单元测试", subtitle: "git commit 前运行，校验编译与行为回归", items: preCommit },
      { key: "full", title: "合并前全量安全与深度审计", subtitle: "提 PR / 合并前运行，覆盖漏洞与冗余代码", items: full },
      { key: "hooks", title: "终端提交拦截钩子", subtitle: "用于同步 git pre-commit 钩子，不计入上方手检档位", items: gitHooks },
    ].filter(g => g.items.length > 0);
  }, [applicableTools]);

  const passedCount = inspectedRun ? groupedChecks.passed.length : 0;
  const issueCount = inspectedRun ? groupedChecks.issues.length : 0;
  const missingCount = inspectedRun ? groupedChecks.missing.length : 0;
  const totalChecksCount = inspectedRun
    ? passedCount + issueCount + missingCount
    : 0;

  // Strictly before any conditional return so React Rules of Hooks are never violated.
  const coverageSegments = useMemo(() => {
    const total = Math.max(1, passedCount + issueCount + missingCount);
    const segs: { key: string; value: number; tone: ChartTone; pattern?: "solid" | "hatched" | "light"; label: string }[] = [];
    if (passedCount > 0) {
      segs.push({ key: "pass", value: passedCount / total, tone: "palette:green", label: `通过 ${passedCount} 项` });
    }
    if (issueCount > 0) {
      segs.push({ key: "fail", value: issueCount / total, tone: "destructive", label: `需处理 ${issueCount} 项` });
    }
    if (missingCount > 0) {
      segs.push({
        key: "missing",
        value: missingCount / total,
        tone: "muted",
        pattern: "hatched",
        label: `缺工具跳过 ${missingCount} 项`,
      });
    }
    return segs;
  }, [passedCount, issueCount, missingCount]);

  if (!supported) {
    return (
      <div className="pj-gov-canvas" data-project-governance={project.id}>
        <div className="pj-gov-inner">
          <section className="pj-gov-panel p-6">
            <EmptyState message="当前预览环境未连接桌面端质量门禁引擎，请在 Helm 桌面端中使用。" />
          </section>
        </div>
      </div>
    );
  }

  const doctor = state?.doctor ?? null;
  const contract = state?.contract ?? null;
  const policy = state?.policy ?? null;
  const hooks = state?.hooks ?? null;
  const breaker = state?.circuitBreaker ?? null;
  const liveViolations = state?.liveViolations ?? [];
  const hasActionableIssues =
    issueCount > 0 ||
    (!isViewingHistory && (liveViolations.length > 0 || breaker?.level === "tripped"));
  const hasMissingGap = missingCount > 0 || missingDoctorTools.length > 0;
  const branchText = state?.branch ? `${project.name} · ${state.branch}` : project.name;

  const handleRunTier = (tier: GateTier) => {
    toast.dismiss();
    setSelectedRunId(null);
    setRunningTier(tier);
    setSubView("checks");
    onRun(tier);
  };

  const handleToggleCheckExpand = (id: string) => {
    setExpandedChecks(prev => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const handleToggleAcceptance = async (criterionId: string) => {
    const currentContract = stateRef.current?.contract;
    if (!bridge?.governanceSaveContract || !currentContract || acceptanceBusyRef.current) return;
    acceptanceBusyRef.current = true;
    try {
      const nextAcc = currentContract.acceptance.map(a =>
        a.id === criterionId ? { ...a, checked: !a.checked } : a,
      );
      const reply = await bridge.governanceSaveContract(
        project.id,
        {
          taskId: currentContract.taskId,
          title: currentContract.title,
          goal: currentContract.goal,
          stage: currentContract.stage,
          baseSha: currentContract.baseSha ?? null,
          allowedPaths: currentContract.allowedPaths,
          forbiddenPaths: currentContract.forbiddenPaths,
          acceptance: nextAcc,
        },
        worktreeId,
      );
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      onStateChange(reply.state);
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      acceptanceBusyRef.current = false;
    }
  };

  const [trustBusy, setTrustBusy] = useState(false);

  const handleSetTrust = async (trusted: boolean) => {
    if (!bridge?.governanceSetTrust || trustBusy) return;
    setTrustBusy(true);
    try {
      const reply = await bridge.governanceSetTrust(project.id, trusted, worktreeId);
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      onStateChange(reply.state);
      toast.show(trusted ? "已信任当前工作区，可运行本地检查与测试" : "已取消当前工作区信任", { tone: "neutral" });
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setTrustBusy(false);
    }
  };

  const handleClearContract = async () => {
    if (!bridge?.governanceClearContract) return;
    setClearingContract(true);
    try {
      const reply = await bridge.governanceClearContract(project.id, worktreeId);
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      onStateChange(reply.state);
      toast.show("已清除本次任务范围");
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setClearingContract(false);
    }
  };

  const handleInitReview = async () => {
    if (!bridge?.governanceInitReview) return;
    setCreatingReview(true);
    try {
      const reply = await bridge.governanceInitReview(project.id, { worktreeId });
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      onStateChange(reply.state);
      toast.show(reply.result.created ? "已生成 REVIEW.md 评审规范模板" : "仓库已存在 REVIEW.md");
      onOpenDoc(reply.result.path);
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setCreatingReview(false);
    }
  };

  const beginMutation = () => {
    const seq = ++mutationSeqRef.current;
    inFlightMutationsRef.current += 1;
    if (inFlightMutationsRef.current > 1) hadConcurrentMutationRef.current = true;
    return seq;
  };
  const commitMutationState = (seq: number, next: ProjectGovernanceState) => {
    if (seq >= lastAppliedMutationSeqRef.current) {
      lastAppliedMutationSeqRef.current = seq;
      onStateChange(next);
    }
  };
  const endMutation = () => {
    inFlightMutationsRef.current = Math.max(0, inFlightMutationsRef.current - 1);
    if (inFlightMutationsRef.current === 0 && hadConcurrentMutationRef.current) {
      hadConcurrentMutationRef.current = false;
      onRefresh();
    }
  };

  const handleQuickApprove = async (violation: ProtectedViolation) => {
    if (!bridge?.governanceApproveViolation || approvingPaths.has(violation.path)) return;
    const seq = beginMutation();
    setApprovingPaths(prev => new Set(prev).add(violation.path));
    try {
      const reply = await bridge.governanceApproveViolation(
        project.id,
        violation.path,
        violation.reason,
        { worktreeId, note: null },
      );
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      commitMutationState(seq, reply.state);
      toast.show(`已按当前内容哈希放行：${violation.path}`);
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setApprovingPaths(prev => {
        const next = new Set(prev);
        next.delete(violation.path);
        return next;
      });
      endMutation();
    }
  };

  const handleRevokeApproval = async (approvalId: string, path: string) => {
    if (!bridge?.governanceRevokeApproval || revokingApprovalIds.has(approvalId)) return;
    const seq = beginMutation();
    setRevokingApprovalIds(prev => new Set(prev).add(approvalId));
    try {
      const reply = await bridge.governanceRevokeApproval(project.id, approvalId, worktreeId);
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      commitMutationState(seq, reply.state);
      toast.show(`已撤销放行：${path}`);
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setRevokingApprovalIds(prev => {
        const next = new Set(prev);
        next.delete(approvalId);
        return next;
      });
      endMutation();
    }
  };

  const handleRerunCheck = async (checkId: string) => {
    if (!bridge?.governanceRunCheck || rerunningCheckIds.has(checkId)) return;
    const seq = beginMutation();
    setRerunningCheckIds(prev => new Set(prev).add(checkId));
    try {
      const reply = await bridge.governanceRunCheck(project.id, checkId, worktreeId);
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      commitMutationState(seq, reply.state);
      if (seq >= lastAppliedMutationSeqRef.current) setSelectedRunId(null);
      const nextCheck = reply.run.checks.find(c => c.id === checkId);
      toast.show(
        nextCheck && (nextCheck.status === "pass" || nextCheck.status === "cached")
          ? `单项重跑通过：${nextCheck.name}`
          : `单项重跑完成：${nextCheck?.name ?? checkId}`,
        nextCheck && (nextCheck.status === "fail" || nextCheck.status === "blocked") ? { tone: "warn" } : undefined,
      );
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setRerunningCheckIds(prev => {
        const next = new Set(prev);
        next.delete(checkId);
        return next;
      });
      endMutation();
    }
  };

  const handleToggleIgnoreTool = async (toolId: string, ignored: boolean) => {
    if (!bridge?.governanceSetToolIgnored || ignoringToolIds.has(toolId)) return;
    const seq = beginMutation();
    setIgnoringToolIds(prev => new Set(prev).add(toolId));
    try {
      const reply = await bridge.governanceSetToolIgnored(project.id, toolId, ignored, worktreeId);
      if (!reply.ok) {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
        return;
      }
      commitMutationState(seq, reply.state);
      toast.show(ignored ? "已在本项目中忽略该外部工具（不计为通过）" : "已恢复启用该外部工具检查");
    } catch (err) {
      toast.show(governanceErrorMessage(err instanceof Error ? err.message : null), { tone: "warn" });
    } finally {
      setIgnoringToolIds(prev => {
        const next = new Set(prev);
        next.delete(toolId);
        return next;
      });
      endMutation();
    }
  };

  const freshness = inspectedRun && !isViewingHistory
    ? formatRunFreshness(inspectedRun.finishedAt, Boolean(state?.latestMatchesHead))
    : null;

  return (
    <div className="pj-gov-canvas" data-project-governance={project.id}>
      <div className="pj-gov-inner">
        {/* Page Header — strictly at most 1 primary CTA on screen */}
        <header className="pj-gov-header">
          <div className="flex min-w-0 flex-col gap-0.5">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-subtitle font-semibold text-foreground">{"质量门禁"}</h2>
              <span className="pj-pill pj-pill-branch" title={branchText}>
                <IconGitBranch size={11} className="shrink-0" aria-hidden="true" />
                <span className="truncate">{branchText}</span>
              </span>
              {freshness ? (
                <span className={"pj-pill " + (freshness.tone === "ok" ? "pj-pill-ok" : "pj-pill-warn")}>
                  {freshness.label}
                </span>
              ) : null}
              {state?.trusted === true ? (
                <span className="pj-pill pj-pill-ok" data-gov-trusted="true">
                  {"已信任工作区"}
                </span>
              ) : null}
              {state?.trusted === true && bridge?.governanceSetTrust ? (
                <Button
                  variant="ghost"
                  size="compact"
                  disabled={trustBusy}
                  onClick={() => void handleSetTrust(false)}
                >
                  {trustBusy ? "处理中…" : "取消信任"}
                </Button>
              ) : null}
              {isViewingHistory ? (
                <span className="pj-pill pj-pill-head">{"历史快照"}</span>
              ) : null}
            </div>
            <p className="text-micro text-muted-foreground">
              {"改前定范围、改完一键检、发现问题与工具缺口一键交接给 Agent，守住代码质量与安全底线。"}
            </p>
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-2">
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconRefresh}
              loading={loading}
              onClick={onRefresh}
            >
              {"刷新状态"}
            </Button>
            {running ? (
              <Button variant="secondary" size="compact" leadingIcon={IconPlayerStop} onClick={onCancel}>
                {"停止检查"}
              </Button>
            ) : (
              <Button
                variant={hasActionableIssues ? "secondary" : "primary"}
                size="compact"
                leadingIcon={IconPlayerPlay}
                onClick={() => handleRunTier("quick")}
              >
                {inspectedRun ? "重跑快速自检" : "立即快速自检"}
              </Button>
            )}
          </div>
        </header>

        {/* Error state banner when governance state failed to load */}
        {error && !loading ? (
          <Banner
            tone="error"
            animate={false}
            title={state ? "刷新质量门禁状态失败（当前显示上次缓存）" : "无法读取质量门禁状态"}
            action={
              <Button variant="secondary" size="compact" leadingIcon={IconRefresh} onClick={onRefresh}>
                {"重试"}
              </Button>
            }
          >
            {error}
          </Banner>
        ) : null}

        {/* Workspace Trust Banner (P0-1: explicit human consent before running repo-local tools) */}
        {state && state.trusted === false ? (
          <Banner
            tone="warn"
            animate={false}
            title="当前工作区尚未信任（仅运行内置只读检查）"
            action={
              bridge?.governanceSetTrust ? (
                <Button
                  variant="primary"
                  size="compact"
                  disabled={trustBusy}
                  onClick={() => handleSetTrust(true)}
                >
                  {trustBusy ? "保存中…" : "信任此工作区"}
                </Button>
              ) : undefined
            }
          >
            {"为防止陌生仓库中的本地脚本或依赖在查看时自动执行，Helm 默认拦截仓库内检查工具与测试命令；确认仓库可信后点击右侧按钮即可解锁完整体检。"}
          </Banner>
        ) : null}

        {/* Panel 1: Hero Verdict + Tier Triggers + Coverage Bar + 3 Defense Metrics */}
        <section className="pj-gov-panel" aria-label="质量门禁总览">
          <div className="pj-gov-overview">
            <Collapse open={isViewingHistory} id="pj-gov-history-strip" aria-label="历史快照提示">
              <div className="pj-gov-history-strip">
                <span className="text-micro text-foreground">
                  {"当前正在回看历史体检快照，与顶栏最新状态不同。"}
                </span>
                <Button variant="secondary" size="compact" onClick={() => setSelectedRunId(null)}>
                  {"回到最新一次"}
                </Button>
              </div>
            </Collapse>

            <div className="pj-gov-hero-top">
              <div className="pj-gov-hero-left">
                <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-micro text-muted-foreground tabular-nums">
                  {inspectedRun ? (
                    <>
                      <span>{`${isViewingHistory ? "历史体检" : "最近体检"} · ${TIER_META[inspectedRun.tier].label}`}</span>
                      <span>{formatDurationMs(inspectedRun.durationMs)}</span>
                      <span>{formatRunWhen(inspectedRun.finishedAt)}</span>
                      {inspectedRun.headSha ? (
                        <code className="pj-pill pj-pill-neutral font-mono">{inspectedRun.headSha.slice(0, 7)}</code>
                      ) : null}
                    </>
                  ) : (
                    <span>{"本地确定性检查 · 不上传源码、不改写业务文件"}</span>
                  )}
                </div>

                <div className="flex min-w-0 items-center gap-2.5">
                  <span
                    className="pj-gov-hero-dot"
                    data-tone={summary.tone}
                    aria-hidden="true"
                  />
                  <h3 className="text-title font-semibold text-foreground">{summary.headline}</h3>
                </div>

                <p className="text-caption text-foreground">{summary.subline}</p>
                <p className="text-micro text-muted-foreground">{`下一步：${summary.nextStep}`}</p>
                {(() => {
                  const persistedHistory = (collaboration?.governanceHistory ?? []).filter(
                    h => !worktreeId || !h.worktreeId || h.worktreeId === worktreeId,
                  );
                  if (!persistedHistory.length) return null;
                  const passedRuns = persistedHistory.filter(h => h.overallStatus === "pass").length;
                  const failedRuns = persistedHistory.filter(h => h.overallStatus === "fail" || h.overallStatus === "blocked").length;
                  return (
                    <p className="text-micro text-muted-foreground tabular-nums" data-gov-history-trend>
                      {`持久化趋势：近期 ${persistedHistory.length} 次记录 · 通过 ${passedRuns} · 未过 ${failedRuns}`}
                    </p>
                  );
                })()}
              </div>

              {state ? (
                <div className="pj-gov-hero-actions">
                  {hasActionableIssues ? (
                    <AgentHandoffButton
                      variant="primary"
                      label="复制检测报告"
                      copiedLabel="已复制报告"
                      previewLabel="预览报告"
                      withPreview
                      handoffTag="gov-hero-run"
                      getPack={() => buildGovernanceRunHandoff(handoffCtx, inspectedRun)}
                    />
                  ) : hasMissingGap ? (
                    <AgentHandoffButton
                      variant="secondary"
                      label="复制缺检报告"
                      copiedLabel="已复制缺检报告"
                      previewLabel="预览报告"
                      withPreview
                      handoffTag="gov-hero-missing"
                      getPack={() =>
                        inspectedRun
                          ? buildGovernanceRunHandoff(handoffCtx, inspectedRun)
                          : buildGovernanceToolGapHandoff(handoffCtx, missingDoctorTools)
                      }
                    />
                  ) : (
                    <AgentHandoffButton
                      variant="ghost"
                      label="复制检测摘要"
                      copiedLabel="已复制摘要"
                      withPreview
                      previewIconOnly
                      handoffTag="gov-hero-summary"
                      getPack={() => buildGovernanceRunHandoff(handoffCtx, inspectedRun)}
                    />
                  )}
                </div>
              ) : null}
            </div>

            {/* Three Human-Friendly Tier Action Cards */}
            <div className="pj-gov-tier-grid" role="group" aria-label="选择检查档位">
              {TIER_ORDER.map(tier => {
                const meta = TIER_META[tier];
                const counts = tierReadinessCounts(doctor, tier, ignoredTools);
                const isRunningThis = running && runningTier === tier;
                const isInspectedThis = !running && inspectedRun?.tier === tier;
                const isLatestThis = !running && !isViewingHistory && state?.latestRun?.tier === tier;
                return (
                  <button
                    key={tier}
                    type="button"
                    className="pj-gov-tier-card"
                    data-active={isRunningThis || isInspectedThis || undefined}
                    data-running={isRunningThis || undefined}
                    disabled={running}
                    onClick={() => handleRunTier(tier)}
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="flex items-center gap-1.5 text-caption font-semibold text-foreground">
                        <IconPlayerPlay size={13} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                        <span>{meta.label}</span>
                      </span>
                      <span className="flex items-center gap-1">
                        {isRunningThis ? (
                          <span className="pj-pill pj-pill-head">{"运行中…"}</span>
                        ) : isViewingHistory && isInspectedThis ? (
                          <span className="pj-pill pj-pill-head">{"正在回看"}</span>
                        ) : isLatestThis ? (
                          <span className="pj-pill pj-pill-neutral">{"上次运行"}</span>
                        ) : (
                          <span className="text-micro text-muted-foreground">{meta.eta}</span>
                        )}
                      </span>
                    </div>
                    <span className="pj-gov-tier-sub text-micro text-muted-foreground">{meta.subtitle}</span>
                    <div className="mt-auto flex items-center justify-between gap-2 pt-1 text-micro tabular-nums">
                      <span className="pj-gov-tier-when text-muted-foreground">{meta.when}</span>
                      <span className={counts.missing > 0 ? "text-muted-foreground" : "pj-tone-ok font-medium"}>
                        {`已就绪 ${counts.ready}/${counts.total}`}
                      </span>
                    </div>
                  </button>
                );
              })}
            </div>

            {/* Coverage Bar (only when a run exists) */}
            {inspectedRun && coverageSegments.length > 0 ? (
              <div className="flex flex-col gap-2">
                <StackBar
                  variant="cost-hero"
                  height={6}
                  segments={coverageSegments}
                  aria-label={`检查覆盖分布：通过 ${passedCount} 项，需处理 ${issueCount} 项，未装工具跳过 ${missingCount} 项`}
                />
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-micro text-muted-foreground tabular-nums">
                  <span className="inline-flex items-center gap-1.5">
                    <span className="pj-gov-legend-dot" data-kind="pass" aria-hidden="true" />
                    <span>{`通过 ${passedCount} 项`}</span>
                  </span>
                  {issueCount > 0 ? (
                    <span className="pj-tone-error inline-flex items-center gap-1.5 font-medium">
                      <span className="pj-gov-legend-dot" data-kind="fail" aria-hidden="true" />
                      <span>{`需处理 ${issueCount} 项`}</span>
                    </span>
                  ) : null}
                  {missingCount > 0 ? (
                    <span className="inline-flex items-center gap-1.5">
                      <span className="pj-gov-legend-dot" data-kind="missing" aria-hidden="true" />
                      <span>{`缺工具跳过 ${missingCount} 项（不计为通过）`}</span>
                    </span>
                  ) : null}
                </div>
              </div>
            ) : null}

            {/* Bottom 3-Column Defense Metrics — symmetrical rounded hover buttons */}
            <div className="pj-gov-metrics">
              <div className="pj-gov-metric-cell">
                <button
                  type="button"
                  className="pj-gov-metric-btn"
                  onClick={() => jumpToSubView("rules")}
                >
                  <div className="pj-storage-metric-head">
                    <span
                      className="pj-storage-metric-dot"
                      data-tone={liveViolations.length > 0 ? "error" : contract ? "ok" : undefined}
                      aria-hidden="true"
                    />
                    <span className="truncate text-caption text-muted-foreground">{"改动边界与范围"}</span>
                  </div>
                  <div className="pj-storage-metric-val">
                    <span
                      className="truncate text-body font-semibold text-foreground"
                      title={contract?.title ?? undefined}
                    >
                      {liveViolations.length > 0
                        ? `${liveViolations.length} 处越界待处理`
                        : contract
                          ? contract.title
                          : "未限定任务范围"}
                    </span>
                  </div>
                  <span className="truncate text-micro text-muted-foreground">
                    {policy
                      ? `受保护文件 ${policy.protectedPaths.length} 条${policy.allowProtectedEdits ? " · 已临时放行" : ""}`
                      : "点击配置范围与受保护文件"}
                  </span>
                </button>
              </div>

              <div className="pj-gov-metric-cell">
                <button
                  type="button"
                  className="pj-gov-metric-btn"
                  onClick={() => {
                    toast.dismiss();
                    if (hooks && hooks.state !== "not_git") setHooksSheetOpen(true);
                    else jumpToSubView("rules");
                  }}
                >
                  <div className="pj-storage-metric-head">
                    <span
                      className="pj-storage-metric-dot"
                      data-tone={hookSummary.tone === "ok" ? "ok" : hookSummary.tone === "warn" ? "warn" : undefined}
                      aria-hidden="true"
                    />
                    <span className="truncate text-caption text-muted-foreground">{"终端提交自动把关"}</span>
                  </div>
                  <div className="pj-storage-metric-val">
                    <span className="truncate text-body font-semibold text-foreground">{hookSummary.label}</span>
                  </div>
                  <span className="truncate text-micro text-muted-foreground">
                    {hooks?.lefthookVersion
                      ? `Lefthook ${hooks.lefthookVersion} · 点击管理`
                      : "命令行 git commit 同样自动拦截"}
                  </span>
                </button>
              </div>

              <div className="pj-gov-metric-cell">
                <button
                  type="button"
                  className="pj-gov-metric-btn"
                  onClick={() => jumpToSubView("tools")}
                >
                  <div className="pj-storage-metric-head">
                    <span
                      className="pj-storage-metric-dot"
                      data-tone={
                        doctor && toolReadiness.extApplicable > 0
                          ? toolReadiness.extMissing === 0
                            ? "ok"
                            : "warn"
                          : "ok"
                      }
                      aria-hidden="true"
                    />
                    <span className="truncate text-caption text-muted-foreground">{"检查工具与评审规范"}</span>
                  </div>
                  <div className="pj-storage-metric-val">
                    <span className="truncate text-body font-semibold text-foreground tabular-nums">
                      {doctor
                        ? `内置 ${toolReadiness.builtin} 项 · 外部 ${toolReadiness.extInstalled}/${toolReadiness.extApplicable}`
                        : error
                          ? "暂未能读取工具状态"
                          : "正在探测环境…"}
                    </span>
                  </div>
                  <span className="truncate text-micro text-muted-foreground">
                    {doctor
                      ? `REVIEW.md ${doctor.docs.hasReviewMd ? "已就绪" : "未创建"}${toolReadiness.extIgnored > 0 ? ` · 已忽略 ${toolReadiness.extIgnored} 项` : ""} · 点击查看清单`
                      : "检测本机静态分析与测试工具"}
                  </span>
                </button>
              </div>
            </div>
          </div>
        </section>

        {/* Contextual Alert Banners (only shown when triggered; static mount avoids flash) */}
        {breaker && breaker.level !== "normal" ? (
          <Banner
            tone={breaker.level === "tripped" ? "error" : "warn"}
            animate={false}
            title={
              breaker.level === "tripped"
                ? `已触发连续失败熔断（连败 ${breaker.consecutiveFailures}/${breaker.threshold} 次）`
                : `连续失败提醒（${breaker.consecutiveFailures}/${breaker.threshold} 次）`
            }
            action={
              <AgentHandoffButton
                variant="secondary"
                label="复制熔断交接单"
                copiedLabel="已复制"
                withPreview
                previewIconOnly
                handoffTag="gov-breaker"
                getPack={() => buildGovernanceBreakerHandoff(handoffCtx)}
              />
            }
          >
            <div className="flex flex-col gap-1.5 text-micro">
              <span>{cleanPlainText(breaker.message)}</span>
              {breaker.repeatedErrorFingerprints.length ? (
                <div className="flex flex-wrap items-center gap-1">
                  <span className="font-medium">{"重复报错点："}</span>
                  {breaker.repeatedErrorFingerprints.map(fp => (
                    <code key={fp} className="pj-gov-path-chip pj-pill-error font-mono" title={fp}>{fp}</code>
                  ))}
                </div>
              ) : null}
            </div>
          </Banner>
        ) : null}

        {/* Panel 2: Clean Segmented Sub-views with Native Motion TabPanel */}
        <section ref={panel2Ref} className="pj-gov-panel" aria-label="质量门禁详情与配置">
          <div className="pj-gov-panel-bar">
            <Segmented
              size="compact"
              value={subView}
              onChange={v => {
                toast.dismiss();
                setSubView(v as GovSubView);
              }}
              aria-label="切换质量门禁子视图"
              items={[
                {
                  value: "checks",
                  label: "检查详情",
                  count: inspectedRun
                    ? issueCount > 0
                      ? `${issueCount} 问题`
                      : `${passedCount}/${totalChecksCount}`
                    : undefined,
                  countTone: inspectedRun && issueCount > 0 ? "danger" : undefined,
                },
                {
                  value: "rules",
                  label: "范围与防线",
                  count: liveViolations.length > 0 ? `${liveViolations.length} 越界` : contract ? "已限定" : undefined,
                  countTone: liveViolations.length > 0 ? "danger" : undefined,
                },
                {
                  value: "tools",
                  label: "工具与规范",
                  count: doctor ? `${toolReadiness.extInstalled}/${toolReadiness.extApplicable}` : undefined,
                },
              ]}
            />

            <div className="flex flex-wrap items-center gap-2">
              {subView === "checks" && recentRuns.length > 1 ? (
                <>
                  {isViewingHistory ? (
                    <Button variant="secondary" size="compact" onClick={() => setSelectedRunId(null)}>
                      {"回到最新一次"}
                    </Button>
                  ) : null}
                  <Select
                    size="compact"
                    aria-label="切换历史体检记录"
                    value={inspectedRun?.runId ?? recentRuns[0].runId}
                    onChange={id => setSelectedRunId(id === state?.latestRun?.runId ? null : id)}
                    options={recentRuns.slice(0, 10).map((r, idx) => ({
                      value: r.runId,
                      label: `${idx === 0 ? "最新 · " : ""}${TIER_META[r.tier].label} · ${formatRunWhen(r.finishedAt)}${r.coverage.failed + r.coverage.blocked > 0 ? ` (${r.coverage.failed + r.coverage.blocked} 问题)` : ""}`,
                    }))}
                  />
                </>
              ) : null}

              {subView === "rules" && !contract && bridge?.governanceSaveContract ? (
                <Button variant="secondary" size="compact" leadingIcon={IconPlus} onClick={() => setContractSheetOpen(true)}>
                  {"设定任务范围"}
                </Button>
              ) : null}

              {subView === "tools" ? (
                <>
                  {missingDoctorTools.length > 0 ? (
                    <AgentHandoffButton
                      variant="secondary"
                      label="复制工具缺口"
                      copiedLabel="已复制报告"
                      withPreview
                      previewIconOnly
                      handoffTag="gov-tools-batch"
                      getPack={() => buildGovernanceToolGapHandoff(handoffCtx, missingDoctorTools)}
                    />
                  ) : null}
                  {installAllMissingCmd ? (
                    <CopyActionButton
                      text={installAllMissingCmd}
                      label="复制安装命令"
                      copiedLabel="已复制命令"
                      variant="secondary"
                    />
                  ) : null}
                  <IconButton
                    icon={IconRefresh}
                    size="compact"
                    label="重新检测工具状态"
                    loading={loading}
                    onClick={onRefresh}
                  />
                </>
              ) : null}
            </div>
          </div>

          <div className="pj-gov-ruler" aria-hidden="true" />

          <div className="pj-gov-list-body">
            <TabPanel panelKey={subView}>
              {subView === "checks" ? (
                <GovernanceChecksView
                  state={state}
                  handoffCtx={handoffCtx}
                  loading={loading}
                  error={error}
                  running={running}
                  isViewingHistory={isViewingHistory}
                  inspectedRun={inspectedRun}
                  groupedChecks={groupedChecks}
                  doctorToolsById={doctorToolsById}
                  expandedChecks={expandedChecks}
                  installMissingInRunCmd={installMissingInRunCmd}
                  traceByPath={traceByPath}
                  traceLoading={traceLoading}
                  rerunningCheckIds={rerunningCheckIds}
                  approvingPaths={approvingPaths}
                  revokingApprovalIds={revokingApprovalIds}
                  ignoringToolIds={ignoringToolIds}
                  canRunSingleCheck={Boolean(bridge?.governanceRunCheck)}
                  canApproveViolation={Boolean(bridge?.governanceApproveViolation)}
                  canIgnoreTool={Boolean(bridge?.governanceSetToolIgnored)}
                  onToggleCheckExpand={handleToggleCheckExpand}
                  onRunTier={handleRunTier}
                  onRefresh={onRefresh}
                  onRerunCheck={id => void handleRerunCheck(id)}
                  onOpenDrawer={setDrawerTarget}
                  onQuickApprove={v => void handleQuickApprove(v)}
                  onRevokeApproval={(id, p) => void handleRevokeApproval(id, p)}
                  onToggleIgnoreTool={(id, ign) => void handleToggleIgnoreTool(id, ign)}
                  onJumpSessionHit={handleJumpSessionHit}
                  onOpenHooksSheet={() => setHooksSheetOpen(true)}
                  onOpenFile={onOpenFile}
                />
              ) : subView === "rules" ? (
                <GovernanceRulesView
                  state={state}
                  collaboration={collaboration}
                  handoffCtx={handoffCtx}
                  canSyncHooks={Boolean(bridge?.governanceSyncHooks) && state?.trusted !== false}
                  canSaveBudget={Boolean(bridge?.governanceSaveBudget)}
                  clearingContract={clearingContract}
                  onOpenContractSheet={() => setContractSheetOpen(true)}
                  onClearContract={() => void handleClearContract()}
                  onToggleAcceptance={id => void handleToggleAcceptance(id)}
                  onOpenPolicySheet={() => setPolicySheetOpen(true)}
                  onOpenHooksSheet={() => setHooksSheetOpen(true)}
                  onOpenBudgetSheet={() => setBudgetSheetOpen(true)}
                />
              ) : (
                <GovernanceToolsView
                  doctor={doctor}
                  error={error}
                  handoffCtx={handoffCtx}
                  toolsByGroup={toolsByGroup}
                  ignoredTools={ignoredTools}
                  ignoringToolIds={ignoringToolIds}
                  canIgnoreTool={Boolean(bridge?.governanceSetToolIgnored)}
                  creatingReview={creatingReview}
                  onRefresh={onRefresh}
                  onToggleIgnoreTool={(id, ign) => void handleToggleIgnoreTool(id, ign)}
                  onInitReview={() => void handleInitReview()}
                  onOpenDoc={onOpenDoc}
                  onOpenPolicySheet={() => setPolicySheetOpen(true)}
                />
              )}
            </TabPanel>
          </div>
        </section>

        {/* Shared Sheets */}
        <GovernanceContractSheet
          open={contractSheetOpen}
          onOpenChange={setContractSheetOpen}
          project={project}
          worktreeId={worktreeId}
          state={state}
          git={git}
          overview={overview}
          onStateChange={onStateChange}
        />
        <GovernancePolicySheet
          open={policySheetOpen}
          onOpenChange={setPolicySheetOpen}
          project={project}
          worktreeId={worktreeId}
          state={state}
          onStateChange={onStateChange}
        />
        <GovernanceHooksSheet
          open={hooksSheetOpen}
          onOpenChange={setHooksSheetOpen}
          project={project}
          worktreeId={worktreeId}
          state={state}
          onStateChange={onStateChange}
        />
        <GovernanceBudgetSheet
          open={budgetSheetOpen}
          onOpenChange={setBudgetSheetOpen}
          project={project}
          worktreeId={worktreeId}
          state={state}
          onStateChange={onStateChange}
        />
        <GovernanceIssueDrawer
          target={drawerTarget}
          onClose={() => setDrawerTarget(null)}
          project={project}
          worktreeId={worktreeId}
          state={state}
          inspectedRun={inspectedRun}
          doctorToolsById={doctorToolsById}
          handoffCtx={handoffCtx}
          traceByPath={traceByPath}
          traceLoading={traceLoading}
          rerunningCheckIds={rerunningCheckIds}
          onStateChange={onStateChange}
          onGitChanged={onGitChanged}
          onRerunCheck={handleRerunCheck}
          onOpenFile={onOpenFile}
          onOpenHooksSheet={() => {
            setDrawerTarget(null);
            setHooksSheetOpen(true);
          }}
          onJumpSessionHit={handleJumpSessionHit}
        />
      </div>
    </div>
  );
}
