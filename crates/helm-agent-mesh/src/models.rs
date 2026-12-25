use chrono::Utc;
use serde::{Deserialize, Serialize};

pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewProfile {
    Fast,
    Frontend,
    Backend,
    Release,
    Custom,
}

impl ReviewProfile {
    pub fn max_rounds(&self) -> u32 {
        match self {
            Self::Fast => 2,
            Self::Frontend => 4,
            Self::Backend => 4,
            Self::Release => 3,
            Self::Custom => 3,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Fast => "快速增量审查",
            Self::Frontend => "前端 UI & Motion 精审",
            Self::Backend => "后端契约与并发审查",
            Self::Release => "发版全量独立终审",
            Self::Custom => "自定义剧本审查",
        }
    }

    pub fn default_playbook_id(&self) -> &'static str {
        match self {
            Self::Fast => "review-fast",
            Self::Frontend => "review-frontend-visual",
            Self::Backend => "review-backend",
            Self::Release => "review-release",
            Self::Custom => "review-fast",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ReviewSeverity {
    P0,
    P1,
    P2,
    P3,
}

impl ReviewSeverity {
    pub fn is_blocking(self) -> bool {
        matches!(self, Self::P0 | Self::P1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    Open,
    FixedPendingVerify,
    VerifiedClosed,
    Reopened,
    Disputed,
    Wontfix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewSessionStatus {
    /// Created locally or awaiting an external Agent to claim via MCP (not running yet).
    #[serde(alias = "open")]
    WaitingForAgent,
    /// Actively claimed / running by an external Agent.
    InProgress,
    AwaitingFix,
    AwaitingReverify,
    SignedOff,
    Escalated,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignoffVerdict {
    Go,
    ConditionalGo,
    NoGo,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomAuditMetrics {
    pub doc_overflow_x: usize,
    pub offscreen_count: usize,
    pub clipped_count: usize,
    pub layout_transition_count: usize,
    pub tiny_text_count: usize,
    pub small_target_count: usize,
    pub broken_image_count: usize,
    pub overlap_count: usize,
    pub non_tabular_num_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFinding {
    pub id: String,
    pub severity: ReviewSeverity,
    pub dimension: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    pub title: String,
    pub observed: String,
    pub expected: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
    pub status: FindingStatus,
    #[serde(default)]
    pub is_regression: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispute_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_cause_fix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sibling_sweep: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard_added: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixReceiptItem {
    pub finding_id: String,
    pub disposition: String, // "fixed" | "disputed" | "wontfix"
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sibling_sweep: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard_added: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRound {
    pub round: u32,
    pub opened_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitted_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_sha: Option<String>,
    pub dirty_fingerprint: String,
    #[serde(default)]
    pub findings: Vec<ReviewFinding>,
    #[serde(default)]
    pub verified_scope: Vec<String>,
    #[serde(default)]
    pub unverified_scope: Vec<String>,
    #[serde(default)]
    pub dom_audits: Vec<DomAuditMetrics>,
    #[serde(default)]
    pub screenshots: Vec<String>,
    #[serde(default)]
    pub receipts: Vec<FixReceiptItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSignoffRecord {
    pub verdict: SignoffVerdict,
    pub signed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_by: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub unverified_scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_sha: Option<String>,
    pub dirty_fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCounts {
    pub p0: usize,
    pub p1: usize,
    pub p2: usize,
    pub p3: usize,
    pub open_blocking: usize,
    pub reopened: usize,
    pub regression: usize,
    pub verified_closed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSession {
    pub session_id: String,
    pub project_id: String,
    pub project_name: String,
    pub worktree_id: String,
    pub worktree_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub profile: ReviewProfile,
    pub playbook_id: String,
    pub title: String,
    pub goal: String,
    pub status: ReviewSessionStatus,
    pub current_round: u32,
    pub max_rounds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_sha: Option<String>,
    pub dirty_fingerprint: String,
    #[serde(default)]
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signoff: Option<ReviewSignoffRecord>,
    pub counts: ReviewCounts,
    pub rounds: Vec<ReviewRound>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshActivityEvent {
    pub id: String,
    pub timestamp: String,
    pub source: String, // "mcp" | "hook" | "desktop" | "dispatch"
    pub agent: String,
    pub action: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScorecardInput {
    /// 1-5: How much user-visible outcome impact this task delivers.
    pub outcome_impact: u8,
    /// 1-5: How much durable product/project value it adds.
    pub project_value: u8,
    /// 1-5: Confidence that we can objectively verify correctness after editing.
    pub verification_confidence: u8,
    /// 1-5: How complete the requirements, files, and acceptance criteria are.
    pub context_completeness: u8,
    /// 1-5: Risk of touching protected boundaries, shared state, or public contracts.
    pub boundary_risk: u8,
    /// 1-5: Ease of rolling back if something goes wrong (5 = trivial rollback).
    pub reversibility: u8,
    /// 1-5: Blast radius / cross-module scope (5 = wide multi-subsystem change).
    pub scope_breadth: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScorecardEvaluation {
    pub mode: String, // "lite" | "standard" | "full"
    pub allow_code_edits: bool,
    pub requires_independent_reviewer: bool,
    pub requires_rollback_plan: bool,
    pub recommended_profile: ReviewProfile,
    pub blockers: Vec<String>,
    pub recommendations: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookEntry {
    pub id: String,
    pub title: String,
    pub category: String, // "review" | "visual" | "cleanup" | "workflow"
    pub description: String,
    pub builtin: bool,
    pub mcp_uri: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    pub content: String,
}
