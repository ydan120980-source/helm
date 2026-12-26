use serde::{Deserialize, Serialize};

/// Honest five-state status for an individual deterministic gate.
/// Missing tools or skipped steps must emit `NotRun`, never `Pass`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateStatus {
    Pass,
    Fail,
    Blocked,
    Cached,
    NotRun,
}

/// Distinguishes real code/test failures from host environment constraints, timeouts,
/// resource backpressure, or workspace trust guards so environment blockers never
/// poison retry circuit-breakers as false code defects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    CodeDefect,
    EnvironmentBlocked,
    Timeout,
    ResourceGuard,
    UntrustedWorkspace,
    Canceled,
}

/// Overall verdict for a governance run.
/// `Pass` is emitted ONLY when every applicable gate executed and passed (zero `NotRun`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverallStatus {
    Pass,
    Partial,
    Fail,
    Blocked,
    NotRun,
}

/// Real-time per-check progress snapshot streamed during a governance run.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GovernanceProgressEvent {
    pub project_id: String,
    pub worktree_id: String,
    pub tier: GateTier,
    /// One of `"prepare"`, `"check_start"`, `"check_done"`, `"finalize"`, `"done"`.
    pub phase: String,
    pub check_id: Option<String>,
    pub check_name: Option<String>,
    pub status: Option<GateStatus>,
    pub completed: usize,
    pub total: usize,
    pub duration_ms: Option<u64>,
    pub summary: Option<String>,
}

/// Execution cadence tier:
/// - `Quick` (Tier 1): fast non-compiling static checks + protected-path guard.
/// - `PreCommit` (Tier 2): `Quick` + typecheck/clippy + project tests (globally serialized).
/// - `Full` (Tier 3): `PreCommit` + dead-code & supply-chain scans + optional E2E (globally serialized).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GateTier {
    #[default]
    Quick,
    PreCommit,
    Full,
}

impl GateTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Quick => "快速体检 (Tier 1)",
            Self::PreCommit => "提交前门禁 (Tier 2)",
            Self::Full => "合并前全量 (Tier 3)",
        }
    }

    pub fn is_heavy(self) -> bool {
        matches!(self, Self::PreCommit | Self::Full)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GovernanceLayer {
    L1,
    L2,
    L3,
    L4,
    L5,
    L6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GovernanceDiagnostic {
    pub tool_id: String,
    pub layer: GovernanceLayer,
    pub severity: DiagnosticSeverity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDoctorEntry {
    pub id: String,
    pub name: String,
    pub layer: GovernanceLayer,
    pub tier: GateTier,
    pub applicable: bool,
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_path: Option<String>,
    pub install_hint: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocPresence {
    pub has_review_md: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_md_path: Option<String>,
    pub has_agents_md: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agents_md_path: Option<String>,
    pub has_policy_file: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_path: Option<String>,
    pub has_allow_file: bool,
    pub has_lefthook_config: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lefthook_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolchainDoctorReport {
    pub project_id: String,
    pub worktree_path: String,
    pub stacks: Vec<String>,
    pub docs: DocPresence,
    pub tools: Vec<ToolDoctorEntry>,
    pub applicable_count: usize,
    pub installed_count: usize,
    pub scanned_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedPathsPolicy {
    pub version: u32,
    pub protected_paths: Vec<String>,
    #[serde(default)]
    pub allow_protected_edits: bool,
    #[serde(default = "default_max_prompt_diagnostics")]
    pub max_diagnostics_in_prompt: usize,
}

fn default_max_prompt_diagnostics() -> usize {
    25
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViolationReason {
    ProtectedPath,
    ForbiddenPath,
    OutsideAllowedPaths,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedViolation {
    pub path: String,
    pub reason: ViolationReason,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_rule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileApproval {
    pub id: String,
    pub worktree_id: String,
    pub path: String,
    pub reason: ViolationReason,
    pub content_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_blob_oid: Option<String>,
    pub note: String,
    pub approved_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovedViolation {
    pub path: String,
    pub reason: ViolationReason,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_rule: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    pub approval: FileApproval,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StaleApprovalNotice {
    pub approval_id: String,
    pub path: String,
    pub reason: ViolationReason,
    pub approved_at: String,
    pub approved_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_sha256: Option<String>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRevertResult {
    pub path: String,
    pub reverted: bool,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ContractStage {
    #[default]
    Specify,
    Plan,
    Implement,
    Verify,
    Ready,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceCriterion {
    pub id: String,
    pub text: String,
    pub checked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskContract {
    pub schema_version: String,
    pub task_id: String,
    pub title: String,
    pub goal: String,
    pub stage: ContractStage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    pub allowed_paths: Vec<String>,
    pub forbidden_paths: Vec<String>,
    pub acceptance: Vec<AcceptanceCriterion>,
    pub contract_digest: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeContractSummary {
    pub worktree_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub contract: TaskContract,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScopeOverlapWarning {
    pub worktree_ids: Vec<String>,
    pub branches: Vec<String>,
    pub task_titles: Vec<String>,
    pub overlapping_patterns: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskContractInput {
    #[serde(default)]
    pub task_id: Option<String>,
    pub title: String,
    pub goal: String,
    #[serde(default)]
    pub stage: ContractStage,
    #[serde(default)]
    pub base_sha: Option<String>,
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    #[serde(default)]
    pub forbidden_paths: Vec<String>,
    #[serde(default)]
    pub acceptance: Vec<AcceptanceCriterion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckRunResult {
    pub id: String,
    pub name: String,
    pub layer: GovernanceLayer,
    pub tier: GateTier,
    pub status: GateStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<FailureKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub summary: String,
    pub diagnostics: Vec<GovernanceDiagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageSummary {
    pub executed: usize,
    pub applicable: usize,
    pub missing: usize,
    pub passed: usize,
    pub failed: usize,
    #[serde(default)]
    pub env_blocked: usize,
    pub blocked: usize,
    pub coverage_pct: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceLedgerEntry {
    pub run_id: String,
    pub project_id: String,
    pub worktree_id: String,
    pub worktree_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub dirty_fingerprint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract_digest: Option<String>,
    pub tier: GateTier,
    pub overall_status: OverallStatus,
    pub verdict_label: String,
    pub coverage: CoverageSummary,
    pub protected_violations: Vec<ProtectedViolation>,
    pub checks: Vec<CheckRunResult>,
    pub fix_prompt: String,
    pub started_at: String,
    pub finished_at: String,
    pub duration_ms: u64,
    #[serde(default)]
    pub single_check_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookSyncState {
    NotGit,
    NotConfigured,
    ConfigOnly,
    Synced,
    CustomHooks,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookSyncStatus {
    pub state: HookSyncState,
    pub lefthook_installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lefthook_version: Option<String>,
    pub config_exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
    pub git_hook_installed: bool,
    pub managed_by_helm: bool,
    #[serde(default)]
    pub supports_hash_approval: bool,
    pub preview_yaml: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookSyncResult {
    pub config_path: String,
    pub wrote_config: bool,
    pub ran_install: bool,
    pub install_ok: bool,
    pub message: String,
    pub status: HookSyncStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GovernanceBudgetPolicy {
    pub enabled: bool,
    pub max_consecutive_failures: u32,
    pub max_session_cost_usd: f64,
    pub max_daily_cost_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaker_reset_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakerLevel {
    Normal,
    Warn,
    Tripped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CircuitBreakerState {
    pub level: BreakerLevel,
    pub consecutive_failures: u32,
    pub threshold: u32,
    pub repeated_error_fingerprints: Vec<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_defect_fused: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tier: Option<GateTier>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCheckRule {
    pub id: String,
    pub name: String,
    pub layer: GovernanceLayer,
    pub tier: GateTier,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_rel: Option<String>,
    #[serde(default = "default_custom_rule_timeout_sec")]
    pub timeout_sec: u64,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_registered_by")]
    pub registered_by: String,
    #[serde(default = "default_rule_source")]
    pub source: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub updated_at: String,
}

fn default_custom_rule_timeout_sec() -> u64 {
    30
}

fn default_registered_by() -> String {
    "agent".to_owned()
}

fn default_rule_source() -> String {
    "helm_store".to_owned()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCheckRuleInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub layer: Option<GovernanceLayer>,
    #[serde(default)]
    pub tier: Option<GateTier>,
    pub command: String,
    #[serde(default)]
    pub cwd_rel: Option<String>,
    #[serde(default)]
    pub timeout_sec: Option<u64>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub registered_by: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCheckReport {
    pub id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_id: Option<String>,
    pub name: String,
    pub layer: GovernanceLayer,
    pub status: GateStatus,
    pub summary: String,
    #[serde(default)]
    pub diagnostics: Vec<GovernanceDiagnostic>,
    pub source_agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_action: Option<String>,
    #[serde(default)]
    pub resolved: bool,
    pub reported_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCheckReportInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub worktree_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub layer: Option<GovernanceLayer>,
    #[serde(default)]
    pub status: Option<GateStatus>,
    pub summary: String,
    #[serde(default)]
    pub diagnostics: Vec<GovernanceDiagnostic>,
    #[serde(default)]
    pub source_agent: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub suggested_action: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGovernanceState {
    pub project_id: String,
    pub worktree_id: String,
    pub worktree_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub dirty_fingerprint: String,
    pub doctor: ToolchainDoctorReport,
    pub policy: ProtectedPathsPolicy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<TaskContract>,
    pub live_violations: Vec<ProtectedViolation>,
    #[serde(default)]
    pub approved_violations: Vec<ApprovedViolation>,
    #[serde(default)]
    pub stale_approvals: Vec<StaleApprovalNotice>,
    #[serde(default)]
    pub ignored_tools: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_run: Option<EvidenceLedgerEntry>,
    pub recent_runs: Vec<EvidenceLedgerEntry>,
    pub latest_matches_head: bool,
    pub running: bool,
    #[serde(default)]
    pub trusted: bool,
    pub hooks: HookSyncStatus,
    pub budget_policy: GovernanceBudgetPolicy,
    pub circuit_breaker: CircuitBreakerState,
    #[serde(default)]
    pub custom_rules: Vec<CustomCheckRule>,
    #[serde(default)]
    pub agent_reports: Vec<AgentCheckReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitReviewResult {
    pub path: String,
    pub created: bool,
    pub already_existed: bool,
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
