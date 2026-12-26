export type GateStatus = "pass" | "fail" | "blocked" | "cached" | "not_run";
export type OverallStatus = "pass" | "partial" | "fail" | "blocked" | "not_run";
export type GateTier = "quick" | "pre_commit" | "full";
export type GovernanceLayer = "L1" | "L2" | "L3" | "L4" | "L5" | "L6";
export type DiagnosticSeverity = "error" | "warning" | "info";
export type ContractStage = "specify" | "plan" | "implement" | "verify" | "ready";
export type ViolationReason = "protected_path" | "forbidden_path" | "outside_allowed_paths";
export type HookSyncState = "not_git" | "not_configured" | "config_only" | "synced" | "custom_hooks";
export type BreakerLevel = "normal" | "warn" | "tripped";

export interface GovernanceDiagnostic {
  toolId: string;
  layer: GovernanceLayer;
  severity: DiagnosticSeverity;
  ruleId?: string | null;
  file?: string | null;
  line?: number | null;
  column?: number | null;
  message: string;
}

export interface ToolDoctorEntry {
  id: string;
  name: string;
  layer: GovernanceLayer;
  tier: GateTier;
  applicable: boolean;
  installed: boolean;
  version?: string | null;
  resolvedPath?: string | null;
  installHint: string;
  reason: string;
}

export interface DocPresence {
  hasReviewMd: boolean;
  reviewMdPath?: string | null;
  hasAgentsMd: boolean;
  agentsMdPath?: string | null;
  hasPolicyFile: boolean;
  policyPath?: string | null;
  hasAllowFile: boolean;
  hasLefthookConfig?: boolean;
  lefthookPath?: string | null;
}

export interface ToolchainDoctorReport {
  projectId: string;
  worktreePath: string;
  stacks: string[];
  docs: DocPresence;
  tools: ToolDoctorEntry[];
  applicableCount: number;
  installedCount: number;
  scannedAt: string;
}

export interface ProtectedPathsPolicy {
  version: number;
  protectedPaths: string[];
  allowProtectedEdits: boolean;
  maxDiagnosticsInPrompt: number;
}

export interface ProtectedViolation {
  path: string;
  reason: ViolationReason;
  source: string;
  matchedRule?: string | null;
  contentSha256?: string | null;
  modifiedAt?: string | null;
  added?: number | null;
  removed?: number | null;
}

export interface FileApproval {
  id: string;
  worktreeId: string;
  path: string;
  reason: ViolationReason;
  contentSha256: string;
  gitBlobOid?: string | null;
  note: string;
  approvedAt: string;
  headSha?: string | null;
}

export interface ApprovedViolation {
  path: string;
  reason: ViolationReason;
  source: string;
  matchedRule?: string | null;
  modifiedAt?: string | null;
  added?: number | null;
  removed?: number | null;
  approval: FileApproval;
}

export interface StaleApprovalNotice {
  approvalId: string;
  path: string;
  reason: ViolationReason;
  approvedAt: string;
  approvedSha256: string;
  currentSha256?: string | null;
  note: string;
}

export interface FileRevertResult {
  path: string;
  reverted: boolean;
  message: string;
}

export interface FileProvenanceHit {
  path: string;
  sessionKey: string;
  agent: string;
  sessionId: string;
  sessionTitle?: string | null;
  sessionEnd?: string | null;
  turnNumber: number;
  itemIndex: number;
  at?: string | null;
  toolName: string;
  added: number;
  removed: number;
  calls: number;
  promptSnippet?: string | null;
  matchedPath: string;
}

export interface FileProvenanceEntry {
  path: string;
  modifiedAt?: string | null;
  exists: boolean;
  contentSha256?: string | null;
  hits: FileProvenanceHit[];
}

export interface GovernanceTraceFilesReply {
  ok: true;
  files: Record<string, FileProvenanceEntry>;
  scanned: number;
  total: number;
}

export interface AcceptanceCriterion {
  id: string;
  text: string;
  checked: boolean;
}

export interface TaskContract {
  schemaVersion: string;
  taskId: string;
  title: string;
  goal: string;
  stage: ContractStage;
  baseSha?: string | null;
  allowedPaths: string[];
  forbiddenPaths: string[];
  acceptance: AcceptanceCriterion[];
  contractDigest: string;
  createdAt: string;
  updatedAt: string;
}

export interface TaskContractInput {
  taskId?: string | null;
  title: string;
  goal: string;
  stage?: ContractStage;
  baseSha?: string | null;
  allowedPaths?: string[];
  forbiddenPaths?: string[];
  acceptance?: AcceptanceCriterion[];
}

export type FailureKind =
  | "code_defect"
  | "environment_blocked"
  | "timeout"
  | "resource_guard"
  | "untrusted_workspace"
  | "canceled";

export interface CheckRunResult {
  id: string;
  name: string;
  layer: GovernanceLayer;
  tier: GateTier;
  status: GateStatus;
  failureKind?: FailureKind | null;
  exitCode?: number | null;
  durationMs: number;
  summary: string;
  diagnostics: GovernanceDiagnostic[];
  commandPreview?: string | null;
  rawOutput?: string | null;
  truncated: boolean;
}

export interface CoverageSummary {
  executed: number;
  applicable: number;
  missing: number;
  passed: number;
  failed: number;
  envBlocked?: number;
  blocked: number;
  coveragePct: number;
}

export interface EvidenceLedgerEntry {
  runId: string;
  projectId: string;
  worktreeId: string;
  worktreePath: string;
  branch?: string | null;
  headSha?: string | null;
  dirtyFingerprint: string;
  contractId?: string | null;
  contractDigest?: string | null;
  tier: GateTier;
  overallStatus: OverallStatus;
  verdictLabel: string;
  coverage: CoverageSummary;
  protectedViolations: ProtectedViolation[];
  checks: CheckRunResult[];
  fixPrompt: string;
  startedAt: string;
  finishedAt: string;
  durationMs: number;
  singleCheckOnly?: boolean;
}

export interface HookSyncStatus {
  state: HookSyncState;
  lefthookInstalled: boolean;
  lefthookVersion?: string | null;
  configExists: boolean;
  configPath?: string | null;
  gitHookInstalled: boolean;
  managedByHelm: boolean;
  supportsHashApproval?: boolean;
  previewYaml: string;
  summary: string;
}

export interface HookSyncResult {
  configPath: string;
  wroteConfig: boolean;
  ranInstall: boolean;
  installOk: boolean;
  message: string;
  status: HookSyncStatus;
}

export interface GovernanceBudgetPolicy {
  enabled: boolean;
  maxConsecutiveFailures: number;
  maxSessionCostUsd: number;
  maxDailyCostUsd: number;
  breakerResetAt?: string | null;
}

export interface CircuitBreakerState {
  level: BreakerLevel;
  consecutiveFailures: number;
  threshold: number;
  repeatedErrorFingerprints: string[];
  message: string;
  sameDefectFused?: string | null;
  activeTier?: GateTier | null;
}

export interface CustomCheckRule {
  id: string;
  name: string;
  layer: GovernanceLayer;
  tier: GateTier;
  command: string;
  cwdRel?: string | null;
  timeoutSec: number;
  description: string;
  registeredBy: string;
  source: string;
  enabled: boolean;
  trusted: boolean;
  updatedAt: string;
}

export interface AgentCheckReport {
  id: string;
  projectId: string;
  worktreeId?: string | null;
  name: string;
  layer: GovernanceLayer;
  status: GateStatus;
  summary: string;
  diagnostics: GovernanceDiagnostic[];
  sourceAgent: string;
  headSha?: string | null;
  stale: boolean;
  suggestedAction?: string | null;
  resolved: boolean;
  reportedAt: string;
}

export interface ProjectGovernanceState {
  projectId: string;
  worktreeId: string;
  worktreePath: string;
  branch?: string | null;
  headSha?: string | null;
  dirtyFingerprint: string;
  doctor: ToolchainDoctorReport;
  policy: ProtectedPathsPolicy;
  contract?: TaskContract | null;
  liveViolations: ProtectedViolation[];
  approvedViolations?: ApprovedViolation[];
  staleApprovals?: StaleApprovalNotice[];
  ignoredTools?: string[];
  latestRun?: EvidenceLedgerEntry | null;
  recentRuns: EvidenceLedgerEntry[];
  latestMatchesHead: boolean;
  running: boolean;
  trusted?: boolean;
  hooks: HookSyncStatus;
  budgetPolicy: GovernanceBudgetPolicy;
  circuitBreaker: CircuitBreakerState;
  customRules?: CustomCheckRule[];
  agentReports?: AgentCheckReport[];
}

export interface InitReviewResult {
  path: string;
  created: boolean;
  alreadyExisted: boolean;
}

export const GATE_STATUS_LABELS: Record<GateStatus, string> = {
  pass: "通过",
  fail: "失败",
  blocked: "受阻",
  cached: "缓存",
  not_run: "未运行",
};

export const OVERALL_STATUS_LABELS: Record<OverallStatus, string> = {
  pass: "全部通过",
  partial: "部分覆盖",
  fail: "未通过",
  blocked: "受阻",
  not_run: "未体检",
};

export const CONTRACT_STAGE_LABELS: Record<ContractStage, string> = {
  specify: "需求澄清",
  plan: "方案设计",
  implement: "编码实现",
  verify: "门禁验收",
  ready: "可合并",
};

export const VIOLATION_REASON_LABELS: Record<ViolationReason, string> = {
  protected_path: "受保护治理路径",
  forbidden_path: "合同禁止路径",
  outside_allowed_paths: "超出允许范围",
};

export const GATE_TIER_SHORT_LABELS: Record<GateTier, string> = {
  quick: "T1",
  pre_commit: "T2",
  full: "T3",
};

export const HOOK_SYNC_STATE_LABELS: Record<HookSyncState, string> = {
  not_git: "非 Git",
  not_configured: "未配置",
  config_only: "待安装激活",
  synced: "已同步",
  custom_hooks: "自定义钩子",
};

export const BREAKER_LEVEL_LABELS: Record<BreakerLevel, string> = {
  normal: "正常",
  warn: "预警",
  tripped: "已熔断",
};

export const GOVERNANCE_ERRORS: Record<string, string> = {
  GOVERNANCE_EXEC_FAILED: "检查执行失败，请重试。",
  GOVERNANCE_CANCELED: "本次检查已取消。",
  GOVERNANCE_CONTRACT_INVALID: "请填写任务名称和目标后再保存。",
  GOVERNANCE_PATH_REJECTED: "目标路径无法写入，已取消操作。",
  GOVERNANCE_WRITE_FAILED: "保存检查配置失败，请检查目录权限。",
  GOVERNANCE_LOCK_POISONED: "内部状态异常，请重启 Helm 后重试。",
  GOVERNANCE_REVERT_UNTRACKED: "这是新建的未跟踪文件，无法用 Git 还原；请打开所在目录手动处理。",
  GOVERNANCE_REVERT_NO_HEAD: "当前仓库还没有首次提交，无法还原文件。",
  GOVERNANCE_REVERT_FAILED: "还原文件失败，请检查文件是否被占用。",
  GOVERNANCE_TOOL_INVALID: "内置必检项不支持忽略。",
  GOVERNANCE_CHECK_UNKNOWN: "未找到对应的检查项。",
  GOVERNANCE_CHECK_NOT_APPLICABLE: "当前项目不适用该检查项。",
  GOVERNANCE_TRACE_FAILED: "查找关联会话失败，请稍后重试。",
  GOVERNANCE_WORKSPACE_UNTRUSTED: "请先信任当前工作区，再运行本地检查或安装钩子。",
};

export function governanceErrorMessage(code: string | null | undefined, fallback = "操作未能完成，请重试。"): string {
  if (!code) return fallback;
  return GOVERNANCE_ERRORS[code] ?? code;
}

export function statusPillClass(status: GateStatus | OverallStatus): string {
  switch (status) {
    case "pass":
    case "cached":
      return "pj-pill-ok";
    case "partial":
      return "pj-pill-warn";
    case "fail":
    case "blocked":
      return "pj-pill-error";
    case "not_run":
    default:
      return "pj-pill-neutral";
  }
}
