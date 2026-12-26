import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  IconDots,
  IconGitBranch,
  IconPlayerPlay,
  IconPlayerStop,
  IconPlus,
  IconRefresh,
  IconRobot,
} from "@tabler/icons-react";
import {
  Banner,
  Button,
  Collapse,
  EmptyState,
  IconButton,
  Menu,
  Segmented,
  Select,
  StackBar,
  TabPanel,
  TaskStageCard,
  toast,
  type ChartTone,
  type TaskStageItem,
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
  type GovernanceProgressEvent,
  type MeshSnapshot,
  type ProjectCollaborationState,
  type ProjectEntry,
  type ProjectGovernanceState,
  type ProjectOverview,
  type ProtectedViolation,
  type ReviewProfile,
  type ReviewSession,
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
  getCheckDisplay,
  isEnvBlockedCheck,
  isToolInTier,
  summarizeGovernanceState,
  summarizeHookStatus,
  summarizeToolReadiness,
  tierReadinessCounts,
} from "./governance-copy";
import { notifyGlobalMeshSurfaceChanged } from "./page-agent-surface";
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
import { GovernanceAgentReviews, REVIEW_PROFILE_MENU } from "./agent-review-section";
import { AgentSurfaceSlot, filterWorkspaceItems } from "./agent-surface-slot";
import { VisualGateStrip } from "./visual-gate-strip";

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
  progressEvents = [],
  onRun,
  onCancel,
  onRefresh,
  onStateChange,
  onGitChanged,
  onOpenDoc,
  onOpenFile,
  meshSnapshot = null,
  onRefreshMesh,
  onStartAgentReview,
  onInspectReview,
  onOpenLibrary,
  onOpenStylePanel,
  onNavigatePage,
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
  progressEvents?: GovernanceProgressEvent[];
  onRun: (tier: GateTier) => void;
  onCancel: () => void;
  onRefresh: () => void;
  onStateChange: (next: ProjectGovernanceState) => void;
  onGitChanged?: () => void;
  onOpenDoc: (relPath: string) => void;
  onOpenFile: (appId: string, relPath: string, line?: number | null, overrideWorktreeId?: string | null) => void;
  meshSnapshot?: MeshSnapshot | null;
  onRefreshMesh?: () => Promise<void> | void;
  onStartAgentReview?: (profile: ReviewProfile) => void;
  onInspectReview?: (session: ReviewSession) => void;
  onOpenLibrary?: () => void;
  onOpenStylePanel?: () => void;
  onNavigatePage?: (page: string) => void;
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
  const [resettingBreaker, setResettingBreaker] = useState(false);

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
  const trustedCustomTotal = useMemo(
    () => (state?.customRules ?? []).filter(r => r.trusted && r.enabled).length,
    [state?.customRules],
  );
  const toolReadiness = useMemo(
    () => summarizeToolReadiness(state?.doctor, ignoredTools, trustedCustomTotal),
    [state?.doctor, ignoredTools, trustedCustomTotal],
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
      { key: "quick", title: "快速自检工具", subtitle: "几秒跑完，不触发编译", items: quick },
      { key: "pre_commit", title: "提交前类型与单元测试", subtitle: "git commit 前运行，校验编译与行为回归", items: preCommit },
      { key: "full", title: "合并前全量安全与深度审计", subtitle: "提 PR / 合并前运行，覆盖漏洞与冗余代码", items: full },
      { key: "hooks", title: "终端提交拦截钩子", subtitle: "同步 git pre-commit 提交拦截", items: gitHooks },
    ].filter(g => g.items.length > 0);
  }, [applicableTools]);

  const customRules = state?.customRules ?? [];
  const untrustedCustomRules = useMemo(
    () => customRules.filter(r => !r.trusted),
    [customRules],
  );
  const trustedCustomRules = useMemo(
    () => customRules.filter(r => r.trusted && r.enabled),
    [customRules],
  );
  const activeAgentReports = useMemo(
    () => (state?.agentReports ?? []).filter(r => !r.resolved),
    [state?.agentReports],
  );
  const [customRuleBusyId, setCustomRuleBusyId] = useState<string | null>(null);
  const [resolvingReportIds, setResolvingReportIds] = useState<Set<string>>(() => new Set());

  const handleTrustCustomRule = async (ruleId: string, trusted: boolean) => {
    if (!bridge?.governanceCustomRuleTrust) return;
    setCustomRuleBusyId(ruleId);
    try {
      const reply = await bridge.governanceCustomRuleTrust(project.id, ruleId, trusted, {
        enabled: true,
        worktreeId,
      });
      if (reply.ok) {
        onStateChange(reply.state);
        toast.show(trusted ? "已批准自定义检查规则加入基底" : "已撤销规则信任");
        notifyGlobalMeshSurfaceChanged("governance-rule");
      } else {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      }
    } catch {
      toast.show("更新自定义规则信任状态异常，请重试", { tone: "warn" });
    } finally {
      setCustomRuleBusyId(null);
    }
  };

  const handleDeleteCustomRule = async (ruleId: string) => {
    if (!bridge?.governanceCustomRuleDelete) return;
    setCustomRuleBusyId(ruleId);
    try {
      const reply = await bridge.governanceCustomRuleDelete(project.id, ruleId, worktreeId);
      if (reply.ok) {
        onStateChange(reply.state);
        toast.show(
          reply.removed
            ? "已移除该自定义检查规则"
            : "该规则来自仓库 .helm/checks.json，已清除信任状态（如需删除请编辑配置文件）",
        );
        notifyGlobalMeshSurfaceChanged("governance-rule");
      } else {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      }
    } catch {
      toast.show("移除自定义检查规则异常，请重试", { tone: "warn" });
    } finally {
      setCustomRuleBusyId(null);
    }
  };

  const handleResolveAgentReport = async (reportId: string, resolved: boolean) => {
    if (!bridge?.governanceAgentReportResolve || resolvingReportIds.has(reportId)) return;
    setResolvingReportIds(prev => new Set(prev).add(reportId));
    try {
      const reply = await bridge.governanceAgentReportResolve(project.id, reportId, resolved, worktreeId);
      if (reply.ok) {
        onStateChange(reply.state);
        toast.show(resolved ? "已标记该 Agent 发现为已处理" : "已重新打开该发现");
        notifyGlobalMeshSurfaceChanged("governance-report");
      } else {
        toast.show(governanceErrorMessage(reply.error), { tone: "warn" });
      }
    } catch {
      toast.show("更新 Agent 发现状态异常，请重试", { tone: "warn" });
    } finally {
      setResolvingReportIds(prev => {
        const next = new Set(prev);
        next.delete(reportId);
        return next;
      });
    }
  };

  const passedCount = inspectedRun ? groupedChecks.passed.length : 0;
  const envBlockedCount = inspectedRun ? groupedChecks.issues.filter(isEnvBlockedCheck).length : 0;
  const codeIssueCount = inspectedRun ? groupedChecks.issues.length - envBlockedCount : 0;
  const issueCount = codeIssueCount;
  const missingCount = inspectedRun ? groupedChecks.missing.length : 0;
  const totalChecksCount = inspectedRun
    ? passedCount + codeIssueCount + envBlockedCount + missingCount
    : 0;

  // Strictly before any conditional return so React Rules of Hooks are never violated.
  const coverageSegments = useMemo(() => {
    const total = Math.max(1, passedCount + codeIssueCount + envBlockedCount + missingCount);
    const segs: { key: string; value: number; tone: ChartTone; pattern?: "solid" | "hatched" | "light"; label: string }[] = [];
    if (passedCount > 0) {
      segs.push({ key: "pass", value: passedCount / total, tone: "palette:green", label: `通过 ${passedCount} 项` });
    }
    if (codeIssueCount > 0) {
      segs.push({ key: "fail", value: codeIssueCount / total, tone: "destructive", label: `需处理 ${codeIssueCount} 项` });
    }
    if (envBlockedCount > 0) {
      segs.push({ key: "env-blocked", value: envBlockedCount / total, tone: "warn", label: `环境受限 ${envBlockedCount} 项` });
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
  }, [passedCount, codeIssueCount, envBlockedCount, missingCount]);

  if (!supported) {
    return (
      <div className="pj-gov-canvas" data-project-governance={project.id}>
        <div className="pj-gov-inner">
          <section className="pj-gov-panel p-6">
            <EmptyState message="代码检查仅在原生桌面版中可用。" />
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
      toast.show(`已放行当前内容：${violation.path}`);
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

  const effectiveRunningTier = running
    ? (progressEvents[0]?.tier ?? runningTier)
    : runningTier;

  const liveRunInfo = useMemo(() => {
    if (!running) return null;
    let total = 0;
    let completed = 0;
    let phase = "prepare";
    let currentName: string | null = null;
    let passed = 0;
    let failed = 0;
    let skipped = 0;
    const activeById = new Map<string, string>();
    for (const ev of progressEvents) {
      phase = ev.phase || phase;
      if (ev.total > total) total = ev.total;
      if (ev.completed > completed) completed = ev.completed;
      if (ev.phase === "check_start" && ev.checkId) {
        const label = ev.checkName || ev.checkId;
        activeById.set(ev.checkId, label);
        currentName = label;
      } else if (ev.phase === "check_done" && ev.checkId) {
        activeById.delete(ev.checkId);
        const st = ev.status ?? "pass";
        if (st === "pass" || st === "cached") passed += 1;
        else if (st === "fail" || st === "blocked") failed += 1;
        else skipped += 1;
        currentName = activeById.size > 0 ? [...activeById.values()][activeById.size - 1] : null;
      }
    }
    const ratio = total > 0 ? Math.max(0.05, Math.min(0.98, (completed + (currentName ? 0.35 : 0)) / total)) : undefined;
    return { phase, total, completed, currentName, passed, failed, skipped, ratio };
  }, [running, progressEvents]);

  const govAgentChips = useMemo(() => {
    const activeSeat = collaboration?.seats.find(s => !worktreeId || s.worktreeId === worktreeId) ?? collaboration?.seats[0] ?? null;
    const ids = activeSeat?.activeAgents?.length ? activeSeat.activeAgents : activeSeat?.primaryAgent ? [activeSeat.primaryAgent] : [];
    return ids.slice(0, 4).map(id => ({ id, agent: id, label: id.charAt(0).toUpperCase() + id.slice(1) }));
  }, [collaboration?.seats, worktreeId]);

  const repeatedCountsById = useMemo(() => {
    const map = new Map<string, number>();
    for (const fp of breaker?.repeatedErrorFingerprints ?? []) {
      const m = /^([a-z0-9_-]+).*?(\d+)\s*次/i.exec(fp.trim());
      if (m) map.set(m[1], Number(m[2]));
    }
    return map;
  }, [breaker?.repeatedErrorFingerprints]);

  const govStages: TaskStageItem[] = useMemo(() => {
    const checks = inspectedRun?.checks ?? [];
    if (running) {
      const tierLabel = effectiveRunningTier ? TIER_META[effectiveRunningTier].label : "代码检查";
      const phase = liveRunInfo?.phase ?? "prepare";
      const total = liveRunInfo?.total ?? 0;
      const completed = liveRunInfo?.completed ?? 0;
      const curName = liveRunInfo?.currentName ?? null;
      const preparing = progressEvents.length === 0 || phase === "prepare";
      const finalizing = phase === "finalize";
      const done = phase === "done";
      const runLive = curName
        ? `正在运行 ${curName}（${completed}/${total || "?"}）`
        : total > 0
          ? `已完成 ${completed}/${total} 项检查`
          : "正在准备检查项…";
      return [
        {
          id: "snap",
          label: "读取工作区",
          liveText: "扫描 Git 变更与工具环境…",
          detail: branchText,
          status: preparing ? "active" : "done",
        },
        {
          id: "run",
          label: `执行${tierLabel}`,
          liveText: runLive,
          detail: runLive,
          status: preparing ? "pending" : finalizing || done ? "done" : "active",
          progress: liveRunInfo?.ratio,
          agent: govAgentChips[0]?.agent,
        },
        {
          id: "rules",
          label: "核对保护规则",
          liveText: "核对受保护目录与任务边界…",
          detail: "检查受保护目录与契约",
          status: done ? "done" : finalizing ? "active" : "pending",
        },
        {
          id: "ledger",
          label: "写入证据账本",
          detail: done ? "已归档检查账本" : "完成后自动归档",
          status: done ? "done" : "pending",
        },
      ];
    }
    // Prioritize real failures & env-blocked items first so the pipeline never hides the actual blocker.
    const rankCheck = (c: CheckRunResult): number => {
      if (c.status === "blocked") return 0;
      if (c.status === "fail" && !isEnvBlockedCheck(c)) return 1;
      if (isEnvBlockedCheck(c)) return 2;
      if (c.status === "pass" || c.status === "cached") return 3;
      return 4;
    };
    const prioritized = [...checks].sort((a, b) => rankCheck(a) - rankCheck(b));
    return prioritized.slice(0, 5).map(check => {
      const disp = getCheckDisplay(check.id, check.name, check.layer, doctorToolsById.get(check.id)?.reason);
      const retries = repeatedCountsById.get(check.id) ?? 0;
      const envBlocked = isEnvBlockedCheck(check);
      const summaryText = check.summary
        ? cleanPlainText(check.summary)
        : check.status === "pass" || check.status === "cached"
          ? "已通过"
          : envBlocked
            ? "本机环境受限"
            : "需要处理";
      const cmdPreview = check.commandPreview?.trim();
      const detailText = cmdPreview && summaryText.length < 24 && !summaryText.includes(cmdPreview)
        ? `${summaryText} · ${cmdPreview}`
        : summaryText;
      return {
        id: check.id,
        label: disp.title,
        detail: detailText,
        duration: check.durationMs > 0 ? formatDurationMs(check.durationMs) : undefined,
        retries: retries > 1 ? retries : undefined,
        branched: (!envBlocked && (check.status === "fail" || check.status === "blocked")) || retries > 1,
        status: check.status === "pass" || check.status === "cached"
          ? "done"
          : envBlocked
            ? "warn"
            : check.status === "fail" || check.status === "blocked"
              ? "fail"
              : "pending",
      };
    });
  }, [running, effectiveRunningTier, liveRunInfo, progressEvents.length, branchText, inspectedRun, govAgentChips, doctorToolsById, repeatedCountsById]);

  const govPhase: "idle" | "running" | "done" | "fail" = running
    ? "running"
    : !inspectedRun
      ? "idle"
      : summary.tone === "error"
        ? "fail"
        : "done";

  return (
    <div className="pj-gov-canvas" data-project-governance={project.id}>
      <div className="pj-gov-inner">
        {/* Page Header — strictly at most 1 primary CTA on screen */}
        <header className="pj-gov-header">
          <div className="flex min-w-0 flex-col gap-0.5">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-subtitle font-semibold text-foreground">{"代码检查"}</h2>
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
              {isViewingHistory ? (
                <span className="pj-pill pj-pill-head">{"历史快照"}</span>
              ) : null}
            </div>
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-2">
            {state?.trusted === true && bridge?.governanceSetTrust ? (
              <Menu
                trigger={<IconButton icon={IconDots} size="compact" label="工作区安全选项" disabled={trustBusy} />}
                items={[
                  {
                    label: trustBusy ? "处理中…" : "取消信任此工作区",
                    disabled: trustBusy,
                    onSelect: () => void handleSetTrust(false),
                  },
                ]}
              />
            ) : null}
            {onStartAgentReview ? (
              <Menu
                trigger={
                  <Button variant="secondary" size="compact" leadingIcon={IconRobot}>
                    {"Agent 审查"}
                  </Button>
                }
                items={[
                  ...REVIEW_PROFILE_MENU.map(entry => ({
                    label: entry.label,
                    onSelect: () => onStartAgentReview(entry.profile),
                  })),
                  ...(onOpenLibrary
                    ? [{ label: "查看规范与界面风格", onSelect: onOpenLibrary }]
                    : []),
                ]}
              />
            ) : null}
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
            title={state ? "刷新失败（当前显示上次结果）" : "无法读取检查状态"}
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
            title="当前工作区尚未信任（仅运行内置基础检查）"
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
            {"为防止陌生仓库脚本自动执行，默认仅运行内置检查；确认可信后可解锁全部工具。"}
          </Banner>
        ) : null}

        {/* Panel 1: Hero Verdict + Tier Triggers + Coverage Bar + 3 Defense Metrics */}
        <section className="pj-gov-panel" aria-label="代码检查总览">
          <div className="pj-gov-overview">
            <Collapse open={isViewingHistory} id="pj-gov-history-strip" aria-label="历史快照提示">
              <div className="pj-gov-history-strip">
                <span className="text-micro text-foreground">
                  {"正在查看历史检查记录。"}
                </span>
                <Button variant="secondary" size="compact" onClick={() => setSelectedRunId(null)}>
                  {"回到最新一次"}
                </Button>
              </div>
            </Collapse>

            <div className="pj-gov-hero-top">
              <div className="pj-gov-hero-left">
                {inspectedRun ? (
                  <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-micro text-muted-foreground tabular-nums">
                    <span>{`${isViewingHistory ? "历史检查" : "最近检查"} · ${TIER_META[inspectedRun.tier].label}`}</span>
                    <span>{formatDurationMs(inspectedRun.durationMs)}</span>
                    <span>{formatRunWhen(inspectedRun.finishedAt)}</span>
                    {inspectedRun.headSha ? (
                      <code className="pj-pill pj-pill-neutral font-mono">{inspectedRun.headSha.slice(0, 7)}</code>
                    ) : null}
                  </div>
                ) : null}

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
                  const partialRuns = Math.max(0, persistedHistory.length - passedRuns - failedRuns);
                  return (
                    <p className="text-micro text-muted-foreground tabular-nums" data-gov-history-trend>
                      {`近期 ${persistedHistory.length} 次记录 · 通过 ${passedRuns}${partialRuns > 0 ? ` · 部分/受限 ${partialRuns}` : ""} · 未过 ${failedRuns}`}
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

            {/* AffectUI-inspired live execution & latest governance pipeline card */}
            {running || govStages.length > 0 ? (
              <TaskStageCard
                data-task-stage="governance-run"
                surface="inset"
                layout="governance"
                title={running ? `正在运行${effectiveRunningTier ? TIER_META[effectiveRunningTier].label : "检查"}` : `检查流水线 · ${inspectedRun ? TIER_META[inspectedRun.tier].label : "最近结果"}`}
                badge={inspectedRun?.headSha ? inspectedRun.headSha.slice(0, 7) : undefined}
                subtitle={running
                  ? liveRunInfo?.currentName
                    ? `当前：${liveRunInfo.currentName} · ${liveRunInfo.completed}/${liveRunInfo.total || "?"}`
                    : liveRunInfo && liveRunInfo.total > 0
                      ? `已完成 ${liveRunInfo.completed}/${liveRunInfo.total} 项`
                      : "实时回传检查进度"
                  : inspectedRun
                    ? `共 ${inspectedRun.checks.length} 项检查`
                    : "选择下方检查档位即可运行"}
                phase={govPhase}
                stages={govStages}
                agents={running ? govAgentChips : undefined}
                progressPct={
                  running
                    ? (liveRunInfo && liveRunInfo.total > 0
                      ? Math.round((liveRunInfo.completed / liveRunInfo.total) * 100)
                      : undefined)
                    : inspectedRun && totalChecksCount > 0
                      ? Math.round((passedCount / totalChecksCount) * 100)
                      : undefined
                }
                elapsedMs={running ? undefined : inspectedRun?.durationMs}
                priority={
                  running
                    ? { label: "执行中", tone: "high" }
                    : govPhase === "fail"
                      ? { label: `${codeIssueCount || 1} 项需处理`, tone: "urgent" }
                      : envBlockedCount > 0
                        ? { label: `${envBlockedCount} 项环境受限`, tone: "warn" }
                        : { label: "全部通过", tone: "ok" }
                }
                action={running ? (
                  <Button variant="secondary" size="compact" leadingIcon={IconPlayerStop} onClick={onCancel}>{"停止"}</Button>
                ) : (
                  <Button variant="secondary" size="compact" leadingIcon={IconPlayerPlay} onClick={() => handleRunTier(inspectedRun?.tier ?? "quick")}>{"重跑"}</Button>
                )}
              />
            ) : null}

            {/* Three Human-Friendly Tier Action Cards */}
            <div className="pj-gov-tier-grid" role="group" aria-label="选择检查档位">
              {TIER_ORDER.map(tier => {
                const meta = TIER_META[tier];
                const customInTier = trustedCustomRules.filter(r => isToolInTier(r.tier, tier)).length;
                const counts = tierReadinessCounts(doctor, tier, ignoredTools, customInTier);
                const isRunningThis = running && effectiveRunningTier === tier;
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

            {/* Coverage Bar — show live running progress while running so stale prior-run counts never contradict active tier */}
            {running ? (
              <div className="flex flex-col gap-2" data-gov-live-bar>
                <StackBar
                  variant="cost-hero"
                  height={6}
                  segments={[
                    {
                      key: "live-done",
                      label: "已完成",
                      value: liveRunInfo && liveRunInfo.total > 0 ? liveRunInfo.completed / liveRunInfo.total : 0.08,
                      tone: liveRunInfo && liveRunInfo.failed > 0 ? "warn" : "palette:green",
                    },
                    {
                      key: "live-rest",
                      label: "进行中",
                      value: liveRunInfo && liveRunInfo.total > 0 ? Math.max(0, 1 - liveRunInfo.completed / liveRunInfo.total) : 0.92,
                      tone: "muted",
                    },
                  ]}
                  aria-label={`正在运行检查：已完成 ${liveRunInfo?.completed ?? 0} / ${liveRunInfo?.total ?? 0} 项`}
                />
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-micro text-muted-foreground tabular-nums">
                  <span>
                    {liveRunInfo && liveRunInfo.total > 0
                      ? `实时进度 ${liveRunInfo.completed} / ${liveRunInfo.total} 项${liveRunInfo.currentName ? ` · 当前 ${liveRunInfo.currentName}` : ""}`
                      : "正在初始化检查环境…"}
                  </span>
                  {liveRunInfo && liveRunInfo.passed > 0 ? <span>{`已通过 ${liveRunInfo.passed} 项`}</span> : null}
                  {liveRunInfo && liveRunInfo.failed > 0 ? <span className="pj-tone-error font-medium">{`需处理 ${liveRunInfo.failed} 项`}</span> : null}
                </div>
              </div>
            ) : inspectedRun && coverageSegments.length > 0 ? (
              <div className="flex flex-col gap-2">
                <StackBar
                  variant="cost-hero"
                  height={6}
                  segments={coverageSegments}
                  aria-label={`检查覆盖分布：通过 ${passedCount} 项，需处理 ${issueCount} 项${envBlockedCount > 0 ? `，本机环境受限 ${envBlockedCount} 项` : ""}，未装工具跳过 ${missingCount} 项`}
                />
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-micro text-muted-foreground tabular-nums">
                  <span className="inline-flex items-center gap-1.5">
                    <span className="pj-gov-legend-dot" data-kind="pass" aria-hidden="true" />
                    <span>{`通过 ${passedCount} 项`}</span>
                  </span>
                  {codeIssueCount > 0 ? (
                    <span className="pj-tone-error inline-flex items-center gap-1.5 font-medium">
                      <span className="pj-gov-legend-dot" data-kind="fail" aria-hidden="true" />
                      <span>{`需处理 ${codeIssueCount} 项`}</span>
                    </span>
                  ) : null}
                  {envBlockedCount > 0 ? (
                    <span className="pj-tone-warn inline-flex items-center gap-1.5 font-medium">
                      <span className="pj-gov-legend-dot" data-kind="warn" aria-hidden="true" />
                      <span>{`本机环境受限 ${envBlockedCount} 项`}</span>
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
                        ? `内置 ${toolReadiness.builtin} 项${toolReadiness.trustedCustom > 0 ? ` · 扩展 ${toolReadiness.trustedCustom} 项` : ""} · 外部 ${toolReadiness.extInstalled}/${toolReadiness.extApplicable}`
                        : error
                          ? "暂未能读取工具状态"
                          : "正在检查环境…"}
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

        {/* Phase 2: Project Visual Redline Hard Gate strip (advisory vs blocking on turn-end hook) */}
        <VisualGateStrip
          surface="panel"
          projectId={project.id}
          worktreeId={worktreeId}
          initialPolicy={meshSnapshot?.visualGatePolicy ?? null}
          initialRules={meshSnapshot?.visualGateRules ?? []}
          onPolicyChanged={onRefreshMesh}
          onOpenCompare={onNavigatePage ? () => onNavigatePage("projects.compare") : undefined}
        />

        {/* Contextual Alert Banners (only shown when triggered; static mount avoids flash) */}
        {breaker && breaker.level !== "normal" ? (
          <Banner
            tone={breaker.level === "tripped" ? "error" : "warn"}
            animate={false}
            title={
              breaker.level === "tripped"
                ? `连续失败熔断（${breaker.consecutiveFailures}/${breaker.threshold} 次）`
                : `连续失败提醒（${breaker.consecutiveFailures}/${breaker.threshold} 次）`
            }
            action={
              <div className="flex flex-wrap items-center gap-1.5">
                {bridge?.governanceResetBreaker ? (
                  <Button
                    variant="ghost"
                    size="compact"
                    loading={resettingBreaker}
                    onClick={async () => {
                      if (!bridge?.governanceResetBreaker) return;
                      setResettingBreaker(true);
                      try {
                        const res = await bridge.governanceResetBreaker(project.id, worktreeId);
                        if (res.ok) {
                          onStateChange(res.state);
                          toast.show("已重置连续失败计数");
                        } else {
                          toast.show(governanceErrorMessage(res.error), { tone: "warn" });
                        }
                      } finally {
                        setResettingBreaker(false);
                      }
                    }}
                  >
                    {"重置计数"}
                  </Button>
                ) : null}
                <AgentHandoffButton
                  variant="secondary"
                  label="交给 Agent 定位"
                  copiedLabel="已复制"
                  withPreview
                  previewIconOnly
                  handoffTag="gov-breaker"
                  getPack={() => buildGovernanceBreakerHandoff(handoffCtx)}
                />
              </div>
            }
          >
            <div className="flex flex-col gap-1.5 text-micro">
              <span>{cleanPlainText(breaker.message)}</span>
              {breaker.repeatedErrorFingerprints.length ? (
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-medium">{"重复报错点："}</span>
                  {breaker.repeatedErrorFingerprints.map(fp => {
                    const match = /^([a-z0-9_-]+)(.*)$/i.exec(fp.trim());
                    const rawId = match?.[1] ?? fp;
                    const suffix = match?.[2] ?? "";
                    const tool = doctorToolsById.get(rawId);
                    const checkMatch = inspectedRun?.checks.find(c => c.id === rawId);
                    const friendly = match
                      ? `${getCheckDisplay(rawId, checkMatch?.name ?? tool?.name ?? rawId, checkMatch?.layer ?? "L4", tool?.reason).title}${suffix}`
                      : fp;
                    return (
                      <span key={fp} className="pj-gov-path-chip pj-pill-neutral" title={fp}>{friendly}</span>
                    );
                  })}
                </div>
              ) : null}
            </div>
          </Banner>
        ) : null}

        {/* Dual-track Track 1: Untrusted custom check rule proposals awaiting explicit human trust */}
        {untrustedCustomRules.length > 0 ? (
          <section className="pj-gov-panel p-4" aria-label="待批准的自定义检查规则" data-gov-custom-proposals>
            <div className="flex flex-col gap-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-caption font-semibold text-foreground">
                  {`Agent 提议新增检查规则（${untrustedCustomRules.length} 项待信任确认）`}
                </span>
                <span className="text-micro text-muted-foreground">
                  {"未经你批准不会自动执行；批准后自动并入对应档位基底"}
                </span>
              </div>
              {untrustedCustomRules.map(rule => (
                <div
                  key={rule.id}
                  className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border/60 bg-muted/20 px-3 py-2.5"
                  data-custom-rule-proposal={rule.id}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-caption font-medium text-foreground">{rule.name}</span>
                      <span className="pj-pill pj-pill-neutral">{TIER_META[rule.tier].label}</span>
                      <span className="text-micro text-muted-foreground">{`来自 ${rule.registeredBy}`}</span>
                    </div>
                    <p className="mt-0.5 truncate font-mono text-micro text-muted-foreground" title={rule.command}>
                      {rule.command}
                    </p>
                    {rule.description ? (
                      <p className="mt-0.5 text-micro text-muted-foreground">{rule.description}</p>
                    ) : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <Button
                      variant="primary"
                      size="compact"
                      loading={customRuleBusyId === rule.id}
                      onClick={() => void handleTrustCustomRule(rule.id, true)}
                    >
                      {"批准加入基底"}
                    </Button>
                    <Button
                      variant="ghost"
                      size="compact"
                      disabled={customRuleBusyId === rule.id}
                      onClick={() => void handleDeleteCustomRule(rule.id)}
                    >
                      {"移除"}
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          </section>
        ) : null}

        {/* Panel 2: Clean Segmented Sub-views with Native Motion TabPanel */}
        <section ref={panel2Ref} className="pj-gov-panel" aria-label="代码检查详情与配置">
          <div className="pj-gov-panel-bar">
            <Segmented
              size="compact"
              value={subView}
              onChange={v => {
                toast.dismiss();
                setSubView(v as GovSubView);
              }}
              aria-label="切换代码检查子视图"
              items={[
                {
                  value: "checks",
                  label: "检查详情",
                  count: inspectedRun
                    ? codeIssueCount > 0
                      ? `${codeIssueCount} 问题`
                      : envBlockedCount > 0
                        ? `${envBlockedCount} 受限`
                        : activeAgentReports.length > 0
                          ? `${activeAgentReports.length} Agent发现`
                          : `${passedCount}/${totalChecksCount}`
                    : activeAgentReports.length > 0
                      ? `${activeAgentReports.length} Agent发现`
                      : undefined,
                  countTone:
                    inspectedRun && codeIssueCount > 0
                      ? "danger"
                      : (inspectedRun && envBlockedCount > 0) || activeAgentReports.length > 0
                        ? "warn"
                        : undefined,
                },
                {
                  value: "rules",
                  label: "规则与范围",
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
                    aria-label="切换历史检查记录"
                    value={inspectedRun?.runId ?? recentRuns[0].runId}
                    onChange={id => setSelectedRunId(id === state?.latestRun?.runId ? null : id)}
                    options={recentRuns.slice(0, 10).map((r, idx) => {
                      const runEnvBlocked = r.coverage.envBlocked ?? (r.checks ?? []).filter(isEnvBlockedCheck).length;
                      const runFailed = Math.max(
                        0,
                        r.coverage.failed - (r.coverage.envBlocked === undefined ? runEnvBlocked : 0),
                      ) + r.coverage.blocked;
                      const suffix = runFailed > 0
                        ? ` (${runFailed} 问题)`
                        : runEnvBlocked > 0
                          ? ` (${runEnvBlocked} 受限)`
                          : "";
                      return {
                        value: r.runId,
                        label: `${idx === 0 ? "最新 · " : ""}${TIER_META[r.tier].label} · ${formatRunWhen(r.finishedAt)}${suffix}`,
                      };
                    })}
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
                  resolvingReportIds={resolvingReportIds}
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
                  onResolveAgentReport={(id, resolved) => void handleResolveAgentReport(id, resolved)}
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
                  trustedCustomRules={trustedCustomRules}
                  customRuleBusyId={customRuleBusyId}
                  canIgnoreTool={Boolean(bridge?.governanceSetToolIgnored)}
                  creatingReview={creatingReview}
                  onRefresh={onRefresh}
                  onToggleIgnoreTool={(id, ign) => void handleToggleIgnoreTool(id, ign)}
                  onRevokeCustomRule={bridge?.governanceCustomRuleTrust ? id => void handleTrustCustomRule(id, false) : undefined}
                  onDeleteCustomRule={bridge?.governanceCustomRuleDelete ? id => void handleDeleteCustomRule(id) : undefined}
                  onInitReview={() => void handleInitReview()}
                  onOpenDoc={onOpenDoc}
                  onOpenPolicySheet={() => setPolicySheetOpen(true)}
                />
              )}
            </TabPanel>
          </div>
        </section>

        {/* Agent Deep Review Sessions & Program-level Custom Surface Slot for projects.governance */}
        {(() => {
          const projectReviews = (meshSnapshot?.sessions ?? []).filter(s => s.projectId === project.id);
          const govItems = filterWorkspaceItems(meshSnapshot?.workspaceItems ?? [], {
            page: "projects.governance",
            projectId: project.id,
            showClosed: false,
          });
          if (projectReviews.length === 0 && govItems.length === 0) return null;
          return (
            <section className="pj-gov-panel p-5" aria-label="Agent 深度审查与自定义发现">
              <div className="flex flex-col gap-5">
                {projectReviews.length > 0 && onInspectReview && onRefreshMesh ? (
                  <GovernanceAgentReviews
                    sessions={projectReviews}
                    agents={meshSnapshot?.agents ?? []}
                    onInspectSession={onInspectReview}
                    onRefreshMesh={onRefreshMesh}
                  />
                ) : null}
                {govItems.length > 0 && onRefreshMesh ? (
                  <AgentSurfaceSlot
                    page="projects.governance"
                    items={meshSnapshot?.workspaceItems ?? []}
                    projectId={project.id}
                    sectionTitle="Agent 同步发现与扩展"
                    onChanged={onRefreshMesh}
                    onOpenFile={(_pid, wtId, relPath, line) => onOpenFile("system", relPath, line, wtId)}
                    onNavigatePage={onNavigatePage}
                    onRunGovernanceTier={tier => handleRunTier(tier)}
                    onOpenStylePanel={onOpenStylePanel}
                  />
                ) : null}
              </div>
            </section>
          );
        })()}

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
