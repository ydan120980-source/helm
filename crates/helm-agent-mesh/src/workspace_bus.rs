//! Program-level extensible Agent Workspace & Declarative Surface Bus.
//!
//! External Agents (via Helm native MCP) and desktop users share one typed, atomic,
//! local-first store for everything discovered or decided during work:
//! - `finding`: newly discovered defects, risks, or visual/performance issues
//! - `plan`: multi-step plans & milestones with live progress
//! - `decision`: open or resolved human-in-the-loop decisions (bidirectional!)
//! - `consensus`: agreed UI styles, design tokens, and engineering conventions
//! - `todo`: unfinished tasks, blockers, and cross-session handoff checklists
//! - `custom_block`: safe declarative Kit UI blocks (metrics, kv, list, steps,
//!   swatches, comparison, markdown, safe whitelisted actions) routed to any page slot.

use crate::models::now_iso;
use crate::review_loop::record_activity;
use crate::store_io::{
    read_json_bounded, sanitize_safe_key, with_file_lock, write_json_atomic, MAX_MESH_JSON_BYTES,
};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ITEMS_PER_PROJECT: usize = 200;
const MAX_BLOCKS_PER_ITEM: usize = 16;
const MAX_ARRAY_ITEMS: usize = 64;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_SHORT_BYTES: usize = 1024;
const MAX_ID_BYTES: usize = 128;

/// Unified site-wide surface registry.
/// Phase 1 mounts `projects.board`, `projects.governance`, and `projects.storage`;
/// all other pages are reserved for zero-rewrite progressive rollout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SurfacePageId {
    #[serde(rename = "projects.board")]
    ProjectsBoard,
    #[serde(rename = "projects.governance")]
    ProjectsGovernance,
    #[serde(rename = "projects.storage")]
    ProjectsStorage,
    #[serde(rename = "projects.overview")]
    ProjectsOverview,
    #[serde(rename = "projects.git")]
    ProjectsGit,
    #[serde(rename = "projects.github")]
    ProjectsGithub,
    #[serde(rename = "projects.budget")]
    ProjectsBudget,
    #[serde(rename = "overview")]
    Overview,
    #[serde(rename = "stats")]
    Stats,
    #[serde(rename = "sessions")]
    Sessions,
    #[serde(rename = "sources")]
    Sources,
    #[serde(rename = "settings")]
    Settings,
}

impl SurfacePageId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProjectsBoard => "projects.board",
            Self::ProjectsGovernance => "projects.governance",
            Self::ProjectsStorage => "projects.storage",
            Self::ProjectsOverview => "projects.overview",
            Self::ProjectsGit => "projects.git",
            Self::ProjectsGithub => "projects.github",
            Self::ProjectsBudget => "projects.budget",
            Self::Overview => "overview",
            Self::Stats => "stats",
            Self::Sessions => "sessions",
            Self::Sources => "sources",
            Self::Settings => "settings",
        }
    }

    pub fn parse_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "projects.board" | "board" => Some(Self::ProjectsBoard),
            "projects.governance" | "governance" | "checks" => Some(Self::ProjectsGovernance),
            "projects.storage" | "storage" | "artifacts" => Some(Self::ProjectsStorage),
            "projects.overview" => Some(Self::ProjectsOverview),
            "projects.git" | "git" => Some(Self::ProjectsGit),
            "projects.github" | "github" => Some(Self::ProjectsGithub),
            "projects.budget" | "budget" => Some(Self::ProjectsBudget),
            "overview" | "quota" => Some(Self::Overview),
            "stats" | "usage" | "cost" => Some(Self::Stats),
            "sessions" => Some(Self::Sessions),
            "sources" | "agents" => Some(Self::Sources),
            "settings" => Some(Self::Settings),
            _ => None,
        }
    }

    pub fn is_mounted_v1(self) -> bool {
        matches!(
            self,
            Self::ProjectsBoard | Self::ProjectsGovernance | Self::ProjectsStorage
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceSlot {
    Top,
    #[default]
    Main,
    Aside,
}

impl SurfaceSlot {
    pub fn parse_loose(raw: Option<&str>) -> Self {
        match raw.unwrap_or("main").trim().to_ascii_lowercase().as_str() {
            "top" | "header" => Self::Top,
            "aside" | "side" | "bottom" => Self::Aside,
            _ => Self::Main,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceItemKind {
    Finding,
    Plan,
    Decision,
    Consensus,
    Todo,
    CustomBlock,
}

impl WorkspaceItemKind {
    pub fn parse_loose(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "finding" | "issue" | "bug" | "risk" => Some(Self::Finding),
            "plan" | "roadmap" | "milestone" => Some(Self::Plan),
            "decision" | "approval" | "question" => Some(Self::Decision),
            "consensus" | "style" | "convention" | "guideline" => Some(Self::Consensus),
            "todo" | "task" | "handoff" | "unfinished" => Some(Self::Todo),
            "custom_block" | "custom" | "widget" | "panel" | "surface" => Some(Self::CustomBlock),
            _ => None,
        }
    }

    pub fn default_page(self) -> SurfacePageId {
        match self {
            Self::Finding => SurfacePageId::ProjectsBoard,
            Self::Plan => SurfacePageId::ProjectsBoard,
            Self::Decision => SurfacePageId::ProjectsBoard,
            Self::Consensus => SurfacePageId::ProjectsBoard,
            Self::Todo => SurfacePageId::ProjectsBoard,
            Self::CustomBlock => SurfacePageId::ProjectsBoard,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Finding => "新发现",
            Self::Plan => "计划",
            Self::Decision => "待拍板",
            Self::Consensus => "共识风格",
            Self::Todo => "未完任务",
            Self::CustomBlock => "自定义模块",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceItemStatus {
    #[default]
    Active,
    PendingHuman,
    Approved,
    Deferred,
    Rejected,
    Resolved,
    Completed,
    Cancelled,
    Archived,
}

impl WorkspaceItemStatus {
    pub fn parse_loose(raw: Option<&str>) -> Option<Self> {
        let s = raw?.trim().to_ascii_lowercase();
        match s.as_str() {
            "active" | "open" | "in_progress" => Some(Self::Active),
            "pending_human" | "pending" | "needs_decision" => Some(Self::PendingHuman),
            "approved" | "accepted" => Some(Self::Approved),
            "deferred" | "later" | "paused" => Some(Self::Deferred),
            "rejected" | "dismissed" => Some(Self::Rejected),
            "resolved" | "fixed" => Some(Self::Resolved),
            "completed" | "done" => Some(Self::Completed),
            "cancelled" | "canceled" => Some(Self::Cancelled),
            "archived" => Some(Self::Archived),
            _ => None,
        }
    }

    pub fn is_closed(self) -> bool {
        matches!(
            self,
            Self::Resolved | Self::Completed | Self::Cancelled | Self::Archived | Self::Rejected
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkspacePriority {
    P0,
    P1,
    P2,
    P3,
    #[default]
    Info,
}

impl WorkspacePriority {
    pub fn parse_loose(raw: Option<&str>) -> Self {
        match raw.unwrap_or("info").trim().to_ascii_uppercase().as_str() {
            "P0" | "CRITICAL" | "URGENT" => Self::P0,
            "P1" | "HIGH" => Self::P1,
            "P2" | "MEDIUM" | "WARN" => Self::P2,
            "P3" | "LOW" => Self::P3,
            _ => Self::Info,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanStepItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, alias = "owner_agent", skip_serializing_if = "Option::is_none")]
    pub owner_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionOption {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsensusToken {
    pub name: String,
    pub value: String,
    /// "color" | "font" | "radius" | "motion" | "spacing" | "text"
    #[serde(default = "default_token_kind", alias = "preview_kind")]
    pub preview_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn default_token_kind() -> String {
    "text".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricDatum {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<String>,
    /// "neutral" | "ok" | "warn" | "error" | "accent"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KvRow {
    pub key: String,
    pub value: String,
    #[serde(default)]
    pub mono: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListItemDatum {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepDatum {
    pub label: String,
    /// "done" | "active" | "pending" | "fail"
    #[serde(default = "default_step_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

fn default_step_status() -> String {
    "pending".to_owned()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparisonRow {
    pub label: String,
    pub left: String,
    pub right: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressItemDatum {
    pub label: String,
    #[serde(default, alias = "value_label", skip_serializing_if = "Option::is_none")]
    pub value_label: Option<String>,
    pub percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceAction {
    pub label: String,
    /// Whitelisted safe intents only:
    /// "copy_text" | "open_file" | "navigate_page" | "resolve_item" | "dismiss_item"
    /// | "run_governance_tier" | "open_storage_cleanup" | "open_style_panel"
    pub intent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// "primary" | "secondary" | "ghost"
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

/// Safe declarative UI blocks rendered 100% by Helm native Kit components.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SurfaceBlock {
    Metrics {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        items: Vec<MetricDatum>,
    },
    Kv {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        rows: Vec<KvRow>,
    },
    List {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        items: Vec<ListItemDatum>,
    },
    Steps {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        steps: Vec<StepDatum>,
    },
    Swatches {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        tokens: Vec<ConsensusToken>,
    },
    Comparison {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default = "default_left_col", alias = "left_label")]
        left_label: String,
        #[serde(default = "default_right_col", alias = "right_label")]
        right_label: String,
        rows: Vec<ComparisonRow>,
    },
    Markdown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        content: String,
    },
    ProgressList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        items: Vec<ProgressItemDatum>,
    },
    Callout {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<String>,
    },
    Actions {
        items: Vec<SurfaceAction>,
    },
}

fn default_left_col() -> String {
    "当前".to_owned()
}
fn default_right_col() -> String {
    "建议".to_owned()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindingPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    #[serde(default, alias = "suggested_fix", skip_serializing_if = "Option::is_none")]
    pub suggested_fix: Option<String>,
    // Phase 2 Experience Compare Studio visual-pinning fields (backward-compatible defaults)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, alias = "component_stack", skip_serializing_if = "Vec::is_empty")]
    pub component_stack: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<String>,
    #[serde(default, alias = "before_after_ref", skip_serializing_if = "Option::is_none")]
    pub before_after_ref: Option<String>,
    #[serde(default, alias = "animation_timestamp_ms", skip_serializing_if = "Option::is_none")]
    pub animation_timestamp_ms: Option<u64>,
    #[serde(default, alias = "playback_rate", skip_serializing_if = "Option::is_none")]
    pub playback_rate: Option<f64>,
    #[serde(default, alias = "promoted_lesson_id", skip_serializing_if = "Option::is_none")]
    pub promoted_lesson_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    #[serde(default)]
    pub steps: Vec<PlanStepItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default)]
    pub options: Vec<DecisionOption>,
    #[serde(default, alias = "chosen_option_id", skip_serializing_if = "Option::is_none")]
    pub chosen_option_id: Option<String>,
    #[serde(default, alias = "user_note", skip_serializing_if = "Option::is_none")]
    pub user_note: Option<String>,
    #[serde(default, alias = "decided_at", skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsensusPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default)]
    pub rules: Vec<String>,
    #[serde(default)]
    pub tokens: Vec<ConsensusToken>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoPayload {
    #[serde(default)]
    pub checklist: Vec<ChecklistItem>,
    #[serde(default, alias = "blocked_by", skip_serializing_if = "Option::is_none")]
    pub blocked_by: Option<String>,
    #[serde(default, alias = "handoff_note", skip_serializing_if = "Option::is_none")]
    pub handoff_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceItem {
    pub id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_id: Option<String>,
    pub target_page: SurfacePageId,
    #[serde(default)]
    pub slot: SurfaceSlot,
    pub kind: WorkspaceItemKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub status: WorkspaceItemStatus,
    #[serde(default)]
    pub priority: WorkspacePriority,
    pub source_agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_ref: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub order: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<FindingPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<DecisionPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consensus: Option<ConsensusPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo: Option<TodoPayload>,
    #[serde(default)]
    pub blocks: Vec<SurfaceBlock>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct UpsertWorkspaceInput {
    pub id: Option<String>,
    pub project_id: String,
    pub project_name: Option<String>,
    pub worktree_id: Option<String>,
    pub target_page: Option<SurfacePageId>,
    pub slot: Option<SurfaceSlot>,
    pub kind: Option<WorkspaceItemKind>,
    pub title: String,
    pub summary: Option<String>,
    pub status: Option<WorkspaceItemStatus>,
    pub priority: Option<WorkspacePriority>,
    pub source_agent: String,
    pub session_ref: Option<String>,
    pub tags: Vec<String>,
    pub pinned: Option<bool>,
    pub order: Option<i32>,
    pub finding: Option<FindingPayload>,
    pub plan: Option<PlanPayload>,
    pub decision: Option<DecisionPayload>,
    pub consensus: Option<ConsensusPayload>,
    pub todo: Option<TodoPayload>,
    pub blocks: Vec<SurfaceBlock>,
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceQueryFilter {
    pub project_id: Option<String>,
    pub target_page: Option<SurfacePageId>,
    pub kind: Option<WorkspaceItemKind>,
    pub include_closed: bool,
    pub only_pending_human: bool,
    pub updated_since: Option<String>,
}

fn clamp_limit(s: String, limit: usize) -> String {
    if s.len() <= limit {
        return s;
    }
    let mut end = limit.saturating_sub(3);
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

fn clamp_text(s: String) -> String {
    clamp_limit(s, MAX_TEXT_BYTES)
}

fn clamp_short(s: String) -> String {
    clamp_limit(s, MAX_SHORT_BYTES)
}

fn clamp_id(s: String) -> String {
    clamp_limit(s.trim().to_owned(), MAX_ID_BYTES)
}

fn sanitize_safe_action_intent(intent: &str) -> String {
    match intent.trim().to_ascii_lowercase().as_str() {
        "copy_text"
        | "open_file"
        | "navigate_page"
        | "resolve_item"
        | "dismiss_item"
        | "run_governance_tier"
        | "open_storage_cleanup"
        | "open_style_panel"
        | "refresh_view"
        | "build_handoff"
        | "add_lesson"
        | "open_agent_terminal" => intent.trim().to_ascii_lowercase(),
        _ => "copy_text".to_owned(),
    }
}

pub(crate) fn sanitize_blocks(blocks: Vec<SurfaceBlock>) -> Vec<SurfaceBlock> {
    blocks
        .into_iter()
        .take(MAX_BLOCKS_PER_ITEM)
        .map(|b| match b {
            SurfaceBlock::Metrics { title, items } => SurfaceBlock::Metrics {
                title: title.map(clamp_short),
                items: items
                    .into_iter()
                    .take(8)
                    .map(|mut m| {
                        m.label = clamp_short(m.label);
                        m.value = clamp_short(m.value);
                        m.delta = m.delta.map(clamp_short);
                        m.tone = m.tone.map(clamp_id);
                        m
                    })
                    .collect(),
            },
            SurfaceBlock::Kv { title, rows } => SurfaceBlock::Kv {
                title: title.map(clamp_short),
                rows: rows
                    .into_iter()
                    .take(MAX_ARRAY_ITEMS)
                    .map(|mut r| {
                        r.key = clamp_short(r.key);
                        r.value = clamp_short(r.value);
                        r.file = r.file.map(clamp_short);
                        r
                    })
                    .collect(),
            },
            SurfaceBlock::List { title, items } => SurfaceBlock::List {
                title: title.map(clamp_short),
                items: items
                    .into_iter()
                    .take(MAX_ARRAY_ITEMS)
                    .map(|mut it| {
                        it.title = clamp_short(it.title);
                        it.subtitle = it.subtitle.map(clamp_short);
                        it.meta = it.meta.map(clamp_short);
                        it.badge = it.badge.map(clamp_id);
                        it.tone = it.tone.map(clamp_id);
                        it.file = it.file.map(clamp_short);
                        it
                    })
                    .collect(),
            },
            SurfaceBlock::Steps { title, steps } => SurfaceBlock::Steps {
                title: title.map(clamp_short),
                steps: steps
                    .into_iter()
                    .take(MAX_ARRAY_ITEMS)
                    .map(|mut s| {
                        s.label = clamp_short(s.label);
                        s.status = clamp_id(s.status);
                        s.detail = s.detail.map(clamp_short);
                        s
                    })
                    .collect(),
            },
            SurfaceBlock::Swatches { title, tokens } => SurfaceBlock::Swatches {
                title: title.map(clamp_short),
                tokens: tokens
                    .into_iter()
                    .take(MAX_ARRAY_ITEMS)
                    .map(|mut t| {
                        t.name = clamp_short(t.name);
                        t.value = clamp_short(t.value);
                        t.preview_kind = clamp_id(t.preview_kind);
                        t.note = t.note.map(clamp_short);
                        t
                    })
                    .collect(),
            },
            SurfaceBlock::Comparison {
                title,
                left_label,
                right_label,
                rows,
            } => SurfaceBlock::Comparison {
                title: title.map(clamp_short),
                left_label: clamp_short(left_label),
                right_label: clamp_short(right_label),
                rows: rows
                    .into_iter()
                    .take(MAX_ARRAY_ITEMS)
                    .map(|mut r| {
                        r.label = clamp_short(r.label);
                        r.left = clamp_short(r.left);
                        r.right = clamp_short(r.right);
                        r.tone = r.tone.map(clamp_id);
                        r
                    })
                    .collect(),
            },
            SurfaceBlock::Markdown { title, content } => SurfaceBlock::Markdown {
                title: title.map(clamp_short),
                content: clamp_text(content),
            },
            SurfaceBlock::ProgressList { title, items } => SurfaceBlock::ProgressList {
                title: title.map(clamp_short),
                items: items
                    .into_iter()
                    .take(MAX_ARRAY_ITEMS)
                    .map(|mut p| {
                        p.label = clamp_short(p.label);
                        p.value_label = p.value_label.map(clamp_short);
                        p.percent = if p.percent.is_finite() {
                            p.percent.clamp(0.0, 100.0)
                        } else {
                            0.0
                        };
                        p.tone = p.tone.map(clamp_id);
                        p.detail = p.detail.map(clamp_short);
                        p
                    })
                    .collect(),
            },
            SurfaceBlock::Callout { title, body, tone } => SurfaceBlock::Callout {
                title: title.map(clamp_short),
                body: clamp_text(body),
                tone: tone.map(clamp_id),
            },
            SurfaceBlock::Actions { items } => SurfaceBlock::Actions {
                items: items
                    .into_iter()
                    .take(6)
                    .map(|mut a| {
                        a.label = clamp_short(a.label);
                        a.intent = sanitize_safe_action_intent(&a.intent);
                        a.value = a.value.map(clamp_short);
                        a.variant = a.variant.map(clamp_id);
                        a
                    })
                    .collect(),
            },
        })
        .collect()
}

fn sanitize_plan(mut p: PlanPayload) -> PlanPayload {
    p.goal = p.goal.map(clamp_short);
    p.steps.truncate(MAX_ARRAY_ITEMS);
    for s in &mut p.steps {
        s.id = clamp_id(std::mem::take(&mut s.id));
        s.title = clamp_short(std::mem::take(&mut s.title));
        s.note = s.note.take().map(clamp_short);
        s.owner_agent = s.owner_agent.take().map(clamp_id);
    }
    p
}

fn sanitize_decision(mut d: DecisionPayload) -> DecisionPayload {
    d.question = d.question.map(clamp_short);
    d.context = d.context.map(clamp_text);
    d.chosen_option_id = d.chosen_option_id.map(clamp_id);
    d.user_note = d.user_note.map(clamp_text);
    d.decided_at = d.decided_at.map(clamp_id);
    d.options.truncate(16);
    for o in &mut d.options {
        o.id = clamp_id(std::mem::take(&mut o.id));
        o.label = clamp_short(std::mem::take(&mut o.label));
        o.summary = o.summary.take().map(clamp_short);
    }
    d
}

fn sanitize_consensus(mut c: ConsensusPayload) -> ConsensusPayload {
    c.domain = c.domain.map(clamp_short);
    c.rationale = c.rationale.map(clamp_text);
    c.rules.truncate(MAX_ARRAY_ITEMS);
    for r in &mut c.rules {
        *r = clamp_short(std::mem::take(r));
    }
    c.tokens.truncate(MAX_ARRAY_ITEMS);
    for t in &mut c.tokens {
        t.name = clamp_short(std::mem::take(&mut t.name));
        t.value = clamp_short(std::mem::take(&mut t.value));
        t.preview_kind = clamp_id(std::mem::take(&mut t.preview_kind));
        t.note = t.note.take().map(clamp_short);
    }
    c
}

fn sanitize_todo(mut t: TodoPayload) -> TodoPayload {
    t.checklist.truncate(MAX_ARRAY_ITEMS);
    for c in &mut t.checklist {
        c.id = clamp_id(std::mem::take(&mut c.id));
        c.text = clamp_short(std::mem::take(&mut c.text));
    }
    t.blocked_by = t.blocked_by.map(clamp_short);
    t.handoff_note = t.handoff_note.map(clamp_text);
    t
}

fn sanitize_finding(mut f: FindingPayload) -> FindingPayload {
    f.category = f.category.map(clamp_short);
    f.file = f.file.map(clamp_short);
    f.observed = f.observed.map(clamp_text);
    f.expected = f.expected.map(clamp_text);
    f.suggested_fix = f.suggested_fix.map(clamp_text);
    f.selector = f.selector.map(|s| clamp_limit(s, 256));
    f.component_stack.truncate(8);
    for c in &mut f.component_stack {
        *c = clamp_limit(std::mem::take(c).trim().to_owned(), 64);
    }
    f.component_stack.retain(|s| !s.is_empty());
    f.viewport = f.viewport.map(|s| clamp_limit(s.trim().to_owned(), 64));
    f.before_after_ref = f.before_after_ref.map(|s| clamp_limit(s, 128));
    f.playback_rate = f
        .playback_rate
        .filter(|r| r.is_finite())
        .map(|r| (r.clamp(0.1, 2.0) * 100.0).round() / 100.0);
    f.promoted_lesson_id = f.promoted_lesson_id.map(clamp_id);
    f
}

fn workspace_dir(data_root: &Path) -> PathBuf {
    data_root.join("mesh").join("workspace")
}

fn project_workspace_file(data_root: &Path, project_id: &str) -> PathBuf {
    workspace_dir(data_root).join(format!("{}.json", sanitize_safe_key(project_id)))
}

fn next_item_id(kind: WorkspaceItemKind, seed: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h = DefaultHasher::new();
    seed.hash(&mut h);
    nanos.hash(&mut h);
    let prefix = match kind {
        WorkspaceItemKind::Finding => "fnd",
        WorkspaceItemKind::Plan => "pln",
        WorkspaceItemKind::Decision => "dec",
        WorkspaceItemKind::Consensus => "cns",
        WorkspaceItemKind::Todo => "tdo",
        WorkspaceItemKind::CustomBlock => "blk",
    };
    format!("{prefix}-{:08x}", (h.finish() & 0xffff_ffff) as u32)
}

fn load_workspace_items_locked(path: &Path, quarantine_on_corrupt: bool) -> Result<Vec<WorkspaceItem>, String> {
    Ok(read_json_bounded::<Vec<WorkspaceItem>>(path, MAX_MESH_JSON_BYTES, quarantine_on_corrupt)?.unwrap_or_default())
}

pub fn load_workspace_items(data_root: &Path, project_id: &str) -> Vec<WorkspaceItem> {
    let path = project_workspace_file(data_root, project_id);
    read_json_bounded::<Vec<WorkspaceItem>>(&path, MAX_MESH_JSON_BYTES, false)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn load_all_workspace_items(data_root: &Path) -> Vec<WorkspaceItem> {
    let dir = workspace_dir(data_root);
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Ok(Some(items)) = read_json_bounded::<Vec<WorkspaceItem>>(&p, MAX_MESH_JSON_BYTES, false) {
            all.extend(items);
        }
    }
    sort_items(&mut all);
    all
}

fn sort_items(items: &mut [WorkspaceItem]) {
    items.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| a.status.is_closed().cmp(&b.status.is_closed()))
            .then_with(|| a.order.cmp(&b.order))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
}

fn save_workspace_items_locked(path: &Path, mut items: Vec<WorkspaceItem>) -> Result<(), String> {
    sort_items(&mut items);
    items.truncate(MAX_ITEMS_PER_PROJECT);
    write_json_atomic(path, &items)
}

pub fn upsert_workspace_item(
    data_root: &Path,
    input: UpsertWorkspaceInput,
) -> Result<WorkspaceItem, String> {
    let title = clamp_text(input.title.trim().to_owned());
    if title.is_empty() {
        return Err("WORKSPACE_TITLE_REQUIRED".to_owned());
    }
    let kind = input.kind.unwrap_or(WorkspaceItemKind::CustomBlock);
    let now = now_iso();
    let path = project_workspace_file(data_root, &input.project_id);
    let clean_id = input.id.map(clamp_id).filter(|s| !s.is_empty());
    let clean_source = clamp_id(input.source_agent);
    let clean_project_name = input.project_name.map(clamp_short);
    let clean_worktree_id = input.worktree_id.map(clamp_id).filter(|s| !s.is_empty());
    let clean_session_ref = input.session_ref.map(clamp_id).filter(|s| !s.is_empty());
    let clean_tags: Vec<String> = input
        .tags
        .into_iter()
        .map(clamp_id)
        .filter(|s| !s.is_empty())
        .take(12)
        .collect();

    let (out, was_update) = with_file_lock(&path, || {
        let mut items = load_workspace_items_locked(&path, true)?;

        if let Some(ref id) = clean_id {
            if let Some(existing) = items.iter_mut().find(|item| item.id == *id) {
                existing.title = title.clone();
                if let Some(summary) = input.summary {
                    existing.summary = Some(clamp_text(summary));
                }
                if let Some(page) = input.target_page {
                    existing.target_page = page;
                }
                if let Some(slot) = input.slot {
                    existing.slot = slot;
                }
                if let Some(status) = input.status {
                    existing.status = status;
                }
                if let Some(priority) = input.priority {
                    existing.priority = priority;
                }
                if !clean_source.is_empty() {
                    existing.source_agent = clean_source.clone();
                }
                if clean_project_name.is_some() {
                    existing.project_name = clean_project_name;
                }
                if clean_worktree_id.is_some() {
                    existing.worktree_id = clean_worktree_id;
                }
                if clean_session_ref.is_some() {
                    existing.session_ref = clean_session_ref;
                }
                if !clean_tags.is_empty() {
                    existing.tags = clean_tags;
                }
                if let Some(pinned) = input.pinned {
                    existing.pinned = pinned;
                }
                if let Some(order) = input.order {
                    existing.order = order;
                }
                if let Some(f) = input.finding {
                    existing.finding = Some(sanitize_finding(f));
                }
                if let Some(p) = input.plan {
                    existing.plan = Some(sanitize_plan(p));
                }
                if let Some(incoming_dec) = input.decision {
                    let mut incoming_dec = sanitize_decision(incoming_dec);
                    // Preserve human response if agent updates context/options without overwriting decision.
                    if let Some(ref prev_dec) = existing.decision {
                        if incoming_dec.chosen_option_id.is_none() {
                            incoming_dec.chosen_option_id = prev_dec.chosen_option_id.clone();
                        }
                        if incoming_dec.user_note.is_none() {
                            incoming_dec.user_note = prev_dec.user_note.clone();
                        }
                        if incoming_dec.decided_at.is_none() {
                            incoming_dec.decided_at = prev_dec.decided_at.clone();
                        }
                    }
                    existing.decision = Some(incoming_dec);
                }
                if let Some(c) = input.consensus {
                    existing.consensus = Some(sanitize_consensus(c));
                }
                if let Some(t) = input.todo {
                    existing.todo = Some(sanitize_todo(t));
                }
                if !input.blocks.is_empty() {
                    existing.blocks = sanitize_blocks(input.blocks);
                }
                existing.updated_at = now;
                let out = existing.clone();
                save_workspace_items_locked(&path, items)?;
                return Ok((out, true));
            }
        }

        let id = clean_id
            .unwrap_or_else(|| next_item_id(kind, &format!("{}:{title}", input.project_id)));
        let default_status = if kind == WorkspaceItemKind::Decision {
            WorkspaceItemStatus::PendingHuman
        } else {
            WorkspaceItemStatus::Active
        };
        let item = WorkspaceItem {
            id: id.clone(),
            project_id: input.project_id.clone(),
            project_name: clean_project_name,
            worktree_id: clean_worktree_id,
            target_page: input.target_page.unwrap_or_else(|| kind.default_page()),
            slot: input.slot.unwrap_or_default(),
            kind,
            title: title.clone(),
            summary: input.summary.map(clamp_text),
            status: input.status.unwrap_or(default_status),
            priority: input.priority.unwrap_or_default(),
            source_agent: if clean_source.is_empty() {
                "agent".to_owned()
            } else {
                clean_source
            },
            session_ref: clean_session_ref,
            tags: clean_tags,
            pinned: input.pinned.unwrap_or(false),
            order: input.order.unwrap_or(0),
            finding: input.finding.map(sanitize_finding),
            plan: input.plan.map(sanitize_plan),
            decision: input.decision.map(sanitize_decision),
            consensus: input.consensus.map(sanitize_consensus),
            todo: input.todo.map(sanitize_todo),
            blocks: sanitize_blocks(input.blocks),
            created_at: now.clone(),
            updated_at: now,
        };
        items.insert(0, item.clone());
        save_workspace_items_locked(&path, items)?;
        Ok((item, false))
    })?;

    record_activity(
        data_root,
        "mcp",
        &out.source_agent,
        "workspace_upsert",
        &format!(
            "{}{}「{}」",
            if was_update { "更新" } else { "发布" },
            out.kind.label(),
            out.title
        ),
        Some(&out.project_id),
        Some(&out.id),
        Some(if !was_update && out.kind == WorkspaceItemKind::Decision { "warn" } else { "neutral" }),
    );
    Ok(out)
}

pub fn query_workspace_items(
    data_root: &Path,
    filter: &WorkspaceQueryFilter,
) -> Vec<WorkspaceItem> {
    let mut items = match filter.project_id.as_deref() {
        Some(pid) => load_workspace_items(data_root, pid),
        None => load_all_workspace_items(data_root),
    };
    items.retain(|item| {
        if let Some(page) = filter.target_page {
            if item.target_page != page {
                return false;
            }
        }
        if let Some(kind) = filter.kind {
            if item.kind != kind {
                return false;
            }
        }
        if filter.only_pending_human && item.status != WorkspaceItemStatus::PendingHuman {
            return false;
        }
        if !filter.include_closed && item.status.is_closed() {
            return false;
        }
        if let Some(ref since) = filter.updated_since {
            if item.updated_at.as_str() < since.as_str() {
                return false;
            }
        }
        true
    });
    sort_items(&mut items);
    items
}

pub fn respond_workspace_decision(
    data_root: &Path,
    project_id: &str,
    item_id: &str,
    status: WorkspaceItemStatus,
    chosen_option_id: Option<String>,
    user_note: Option<String>,
) -> Result<WorkspaceItem, String> {
    let path = project_workspace_file(data_root, project_id);
    let out = with_file_lock(&path, || {
        let mut items = load_workspace_items_locked(&path, true)?;
        let item = items
            .iter_mut()
            .find(|i| i.id == item_id)
            .ok_or_else(|| "WORKSPACE_ITEM_NOT_FOUND".to_owned())?;
        let now = now_iso();
        item.status = status;
        let dec = item.decision.get_or_insert_with(DecisionPayload::default);
        if let Some(opt) = chosen_option_id {
            dec.chosen_option_id = Some(clamp_id(opt));
        }
        if let Some(note) = user_note {
            let trimmed = note.trim();
            dec.user_note = if trimmed.is_empty() {
                None
            } else {
                Some(clamp_text(trimmed.to_owned()))
            };
        }
        dec.decided_at = Some(now.clone());
        item.updated_at = now;
        let out = item.clone();
        save_workspace_items_locked(&path, items)?;
        Ok(out)
    })?;
    let verb = match status {
        WorkspaceItemStatus::Approved => "已同意",
        WorkspaceItemStatus::Deferred => "已暂缓",
        WorkspaceItemStatus::Rejected => "已驳回",
        _ => "已更新",
    };
    record_activity(
        data_root,
        "desktop",
        "user",
        "workspace_decision",
        &format!("{verb}「{}」", out.title),
        Some(project_id),
        Some(&out.id),
        Some(if status == WorkspaceItemStatus::Approved { "ok" } else { "neutral" }),
    );
    Ok(out)
}

pub fn toggle_workspace_step(
    data_root: &Path,
    project_id: &str,
    item_id: &str,
    step_id: &str,
    done: bool,
) -> Result<WorkspaceItem, String> {
    let path = project_workspace_file(data_root, project_id);
    with_file_lock(&path, || {
        let mut items = load_workspace_items_locked(&path, true)?;
        let item = items
            .iter_mut()
            .find(|i| i.id == item_id)
            .ok_or_else(|| "WORKSPACE_ITEM_NOT_FOUND".to_owned())?;
        let mut plan_matched = false;
        let mut todo_matched = false;
        if let Some(ref mut plan) = item.plan {
            for s in &mut plan.steps {
                if s.id == step_id {
                    s.done = done;
                    plan_matched = true;
                }
            }
        }
        if let Some(ref mut todo) = item.todo {
            for c in &mut todo.checklist {
                if c.id == step_id {
                    c.done = done;
                    todo_matched = true;
                }
            }
        }
        if !plan_matched && !todo_matched {
            return Err("WORKSPACE_STEP_NOT_FOUND".to_owned());
        }
        let has_any_steps = item.plan.as_ref().is_some_and(|p| !p.steps.is_empty())
            || item.todo.as_ref().is_some_and(|t| !t.checklist.is_empty());
        let all_plan_done = item
            .plan
            .as_ref()
            .is_none_or(|p| p.steps.iter().all(|s| s.done));
        let all_todo_done = item
            .todo
            .as_ref()
            .is_none_or(|t| t.checklist.iter().all(|c| c.done));
        if has_any_steps && all_plan_done && all_todo_done {
            item.status = WorkspaceItemStatus::Completed;
        } else if item.status == WorkspaceItemStatus::Completed {
            item.status = WorkspaceItemStatus::Active;
        }
        item.updated_at = now_iso();
        let out = item.clone();
        save_workspace_items_locked(&path, items)?;
        Ok(out)
    })
}

pub fn update_workspace_item_status(
    data_root: &Path,
    project_id: &str,
    item_id: &str,
    status: WorkspaceItemStatus,
    actor: &str,
) -> Result<WorkspaceItem, String> {
    let path = project_workspace_file(data_root, project_id);
    let out = with_file_lock(&path, || {
        let mut items = load_workspace_items_locked(&path, true)?;
        let item = items
            .iter_mut()
            .find(|i| i.id == item_id)
            .ok_or_else(|| "WORKSPACE_ITEM_NOT_FOUND".to_owned())?;
        item.status = status;
        item.updated_at = now_iso();
        let out = item.clone();
        save_workspace_items_locked(&path, items)?;
        Ok(out)
    })?;
    record_activity(
        data_root,
        if actor == "user" || actor == "desktop" { "desktop" } else { "mcp" },
        actor,
        "workspace_status",
        &format!("更新「{}」状态", out.title),
        Some(project_id),
        Some(&out.id),
        Some("neutral"),
    );
    Ok(out)
}

pub fn delete_workspace_item(
    data_root: &Path,
    project_id: &str,
    item_id: &str,
) -> Result<bool, String> {
    let path = project_workspace_file(data_root, project_id);
    with_file_lock(&path, || {
        let mut items = load_workspace_items_locked(&path, true)?;
        let before = items.len();
        items.retain(|i| i.id != item_id);
        if items.len() != before {
            save_workspace_items_locked(&path, items)?;
            return Ok(true);
        }
        Ok(false)
    })
}

/// Ultra-cheap directory fingerprint (`mtime` + `len`) across `{data_root}/mesh`,
/// `{data_root}/mesh/workspace`, and per-project `{data_root}/mesh/{project_id}/review_sessions.json`
/// so the desktop window detects external MCP writes with zero polling waste.
pub fn mesh_data_revision_stamp(data_root: &Path) -> u64 {
    let mesh_dir = data_root.join("mesh");
    let mut h = DefaultHasher::new();
    let mut entries_to_hash: Vec<(String, u64, u128)> = Vec::new();
    let mut collect_file = |tag: String, path: &Path| {
        if let Ok(meta) = fs::metadata(path) {
            if meta.is_file() {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                entries_to_hash.push((tag, meta.len(), mtime));
            }
        }
    };

    if let Ok(rd) = fs::read_dir(&mesh_dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if p.is_file() {
                collect_file(format!("root/{name}"), &p);
            } else if p.is_dir() {
                if name == "workspace" {
                    if let Ok(wrd) = fs::read_dir(&p) {
                        for wentry in wrd.flatten() {
                            let wp = wentry.path();
                            let wname = wentry.file_name().to_string_lossy().into_owned();
                            collect_file(format!("ws/{wname}"), &wp);
                        }
                    }
                } else {
                    for fname in ["review_sessions_v2.json", "review_sessions.json"] {
                        let rev = p.join(fname);
                        collect_file(format!("rev/{name}/{fname}"), &rev);
                    }
                }
            }
        }
    }
    entries_to_hash.sort_by(|a, b| a.0.cmp(&b.0));
    for row in entries_to_hash {
        row.hash(&mut h);
    }
    h.finish()
}

pub const CUSTOM_SURFACE_SCHEMA_MD: &str = r#"# Helm Custom Surface, Custom Views & Agent Knowledge Bus Protocol

External Agents connected to Helm native MCP (`helm.exe --mcp-server`) or headless CLI (`helm.exe --cli ...`) can publish structured workspace state, build persistent refreshable Custom Views, inspect context health, assemble lossless handoff bundles, and maintain project lessons.

## 0. MCP Tools Overview (55 Tools)
- **Context, Governance & Storage (8)**: `helm_list_projects`, `helm_get_project_context`, `helm_check_path_guard`, `helm_run_checks`, `helm_scan_stale_artifacts`, `helm_clean_stale_artifacts`, `helm_scorecard_evaluate`, `helm_doctor_inspect`.
- **Dual-Track Code Check Extensions (5)**: `helm_check_rule_list`, `helm_check_rule_upsert` (always starts `trusted=false` until human approval), `helm_check_rule_delete`, `helm_check_report_upsert`, `helm_check_report_resolve`.
- **Dual-Track Storage Extensions (5)**: `helm_storage_rule_list`, `helm_storage_rule_upsert`, `helm_storage_rule_delete`, `helm_storage_finding_upsert`, `helm_storage_finding_resolve`.
- **Zero-Credential Telemetry & Hot Health Signals (9)**: `helm_quota_overview`, `helm_quota_alerts`, `helm_usage_stats`, `helm_usage_sources_health`, `helm_sessions_search`, `helm_session_detail`, `helm_app_health`, `helm_signals_list`, `helm_signals_ack` (plus live `resources/subscribe` push on `helm://signals/inbox`, `helm://health/live`, `helm://quota/summary`, `helm://usage/summary`).
- **Independent Review Loop (5)**: `helm_review_open_round`, `helm_review_submit_ledger`, `helm_review_submit_receipt`, `helm_review_signoff`, `helm_review_cancel`.
- **Workspace Knowledge Bus (5)**: `helm_workspace_upsert`, `helm_workspace_batch_upsert`, `helm_workspace_query`, `helm_workspace_resolve`, `helm_workspace_delete`.
- **Style Profile (2)**: `helm_style_get`, `helm_style_propose`.
- **Custom Views (3)**: `helm_view_list`, `helm_view_upsert`, `helm_view_delete`.
- **Context Health & Lossless Handoff (2)**: `helm_context_inspect`, `helm_handoff_build`.
- **Project Lessons Memory (3)**: `helm_lesson_list`, `helm_lesson_add`, `helm_lesson_delete`.
- **Visual Hard Gate & Compare Studio (5)**: `helm_visual_gate_get`, `helm_visual_gate_set`, `helm_compare_session_list`, `helm_compare_session_upsert`, `helm_finding_promote_lesson`.
- **Performance Autopsy Studio (3)**: `helm_perf_autopsy_list`, `helm_perf_autopsy_record`, `helm_perf_autopsy_probe`.

## 1. Supported Pages (`target_page`, all 12 mounted)
- `projects.board` — Global Agent Hub (decisions, plans, todos, findings, style consensus, custom views, context health, project lessons)
- `projects.governance` — Code checks & independent review sessions
- `projects.storage` — Artifacts, stale caches, and cleanup proposals
- `overview`, `stats`, `sessions`, `projects.overview`, `projects.git`, `projects.github`, `projects.budget`, `sources`, `settings`

## 2. First-Class Workspace Entity Kinds (`kind`)
1. `decision` — `decision: { question, context, options: [{ id, label, summary, recommended }] }`
2. `plan` — `plan: { goal, steps: [{ id, title, done, note, ownerAgent }] }`
3. `todo` — `todo: { checklist: [{ id, text, done }], blockedBy, handoffNote }`
4. `finding` — `finding: { category, file, line, observed, expected, suggestedFix, selector?, componentStack?, viewport?, beforeAfterRef?, animationTimestampMs?, playbackRate?, promotedLessonId? }`
5. `consensus` — `consensus: { domain, rules: [...], tokens: [{ name, value, previewKind, note }], rationale }`
6. `custom_block` — Render safe declarative Helm Kit sections via `blocks[]`.

## 3. Persistent Refreshable Custom Views (`CustomViewSpec` via `helm_view_upsert` / `helm --cli view save --stdin`)
- **Mount**: `{ "kind": "standalone_tab" }` or `{ "kind": "page_slot", "page": "projects.board", "slot": "main" }` (allowed `slot`: `"top" | "main" | "aside"`).
- **Refresh**: `{ "mode": "manual" | "on_focus" | "interval", "intervalSec": 60 }` (`intervalSec >= 30`, auto-paused when window is hidden/unfocused).
- **Safe Built-in Data Sources (`dataSources[].source`, 10 read-only sources, zero arbitrary commands)**:
  `projects_summary` | `git_worktrees` | `governance_status` | `workspace_items` | `context_health` | `recent_sessions` | `quota_summary` | `usage_window` | `lessons` | `perf_evidence`
- **Icons (allowlisted)**: `layout-dashboard`, `checklist`, `shield-check`, `cpu`, `git-branch`, `sparkles`, `alert-triangle`, `activity`, `book`, `terminal`, `gauge`, `layers`.

Minimal `helm_view_upsert` example:
```json
{
  "cwd": "E:/repo",
  "id": "release-pulse",
  "title": "发版体检看板",
  "icon": "shield-check",
  "mount": { "kind": "standalone_tab" },
  "refresh": { "mode": "interval", "intervalSec": 60 },
  "dataSources": [
    { "id": "gov", "source": "governance_status", "title": "代码门禁" },
    { "id": "ctx", "source": "context_health", "title": "上下文健康" }
  ],
  "blocks": [
    { "type": "callout", "title": "提示", "body": "窗口失焦时自动暂停定时刷新。", "tone": "neutral" }
  ]
}
```

## 4. Declarative Kit Blocks (`blocks[]`, 10 block types)
Every block inherits Helm's native UI style (or the active Style Profile) with zero raw CSS or scripts:
- `metrics`: `{ "type": "metrics", "title"?, "items": [{ "label", "value", "delta"?, "tone"? }] }`
- `kv`: `{ "type": "kv", "title"?, "rows": [{ "key", "value", "mono"?, "file"?, "line"? }] }`
- `list`: `{ "type": "list", "title"?, "items": [{ "title", "subtitle"?, "meta"?, "badge"?, "tone"?, "file"?, "line"? }] }`
- `steps`: `{ "type": "steps", "title"?, "steps": [{ "label", "status": "done|active|pending|fail", "detail"? }] }`
- `swatches`: `{ "type": "swatches", "title"?, "tokens": [{ "name", "value", "previewKind": "color|font|radius|motion|spacing", "note"? }] }`
- `comparison`: `{ "type": "comparison", "title"?, "leftLabel", "rightLabel", "rows": [{ "label", "left", "right", "tone"? }] }`
- `markdown`: `{ "type": "markdown", "title"?, "content" }`
- `progress_list`: `{ "type": "progress_list", "title"?, "items": [{ "label", "percent": 0..100, "valueLabel"?, "detail"?, "tone"? }] }`
- `callout`: `{ "type": "callout", "title"?, "body", "tone"?: "neutral|ok|warn|error|accent" }`
- `actions`: `{ "type": "actions", "items": [{ "label", "intent", "value"?, "line"?, "variant"? }] }`

Allowed action `intent` values (12 total):
`copy_text`, `open_file`, `navigate_page`, `resolve_item`, `dismiss_item`, `run_governance_tier`, `open_storage_cleanup`, `open_style_panel`, `refresh_view`, `build_handoff`, `add_lesson`, `open_agent_terminal`.

## 5. Style Customization
- Call `helm_style_get` to inspect Helm's native tokens and active Style Profile.
- Call `helm_style_propose` to propose a refined accent, density, radius, or surface style for human confirmation in Helm.
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn workspace_entities_and_human_decision_roundtrip() {
        let dir = tempdir().unwrap();

        let dec = upsert_workspace_item(
            dir.path(),
            UpsertWorkspaceInput {
                project_id: "p1".to_owned(),
                project_name: Some("Helm".to_owned()),
                target_page: Some(SurfacePageId::ProjectsBoard),
                kind: Some(WorkspaceItemKind::Decision),
                title: "缓存层选型".to_owned(),
                summary: Some("是否用原子 JSON 替代重型嵌入库".to_owned()),
                priority: Some(WorkspacePriority::P1),
                slot: Some(SurfaceSlot::Aside),
                source_agent: "claude".to_owned(),
                decision: Some(DecisionPayload {
                    question: Some("选择哪种本地存储方案？".to_owned()),
                    context: Some("安装包需保持 15 MiB 以内".to_owned()),
                    options: vec![
                        DecisionOption {
                            id: "atomic-json".to_owned(),
                            label: "原子 JSON（零新增依赖）".to_owned(),
                            summary: Some("体积增量为 0".to_owned()),
                            recommended: true,
                        },
                        DecisionOption {
                            id: "sqlite".to_owned(),
                            label: "SQLite".to_owned(),
                            summary: None,
                            recommended: false,
                        },
                    ],
                    ..DecisionPayload::default()
                }),
                ..UpsertWorkspaceInput::default()
            },
        )
        .unwrap();
        assert_eq!(dec.status, WorkspaceItemStatus::PendingHuman);

        // User approves from Helm UI -> agent queries and sees chosen option + note.
        let answered = respond_workspace_decision(
            dir.path(),
            "p1",
            &dec.id,
            WorkspaceItemStatus::Approved,
            Some("atomic-json".to_owned()),
            Some("保持轻量".to_owned()),
        )
        .unwrap();
        assert_eq!(answered.status, WorkspaceItemStatus::Approved);
        assert_eq!(
            answered.decision.as_ref().and_then(|d| d.chosen_option_id.as_deref()),
            Some("atomic-json")
        );

        // Subsequent agent update preserves human response.
        let updated = upsert_workspace_item(
            dir.path(),
            UpsertWorkspaceInput {
                id: Some(dec.id.clone()),
                project_id: "p1".to_owned(),
                kind: Some(WorkspaceItemKind::Decision),
                title: "缓存层选型（已更新说明）".to_owned(),
                source_agent: "claude".to_owned(),
                decision: Some(DecisionPayload {
                    question: Some("选择哪种本地存储方案？".to_owned()),
                    ..DecisionPayload::default()
                }),
                ..UpsertWorkspaceInput::default()
            },
        )
        .unwrap();
        assert_eq!(
            updated.decision.as_ref().and_then(|d| d.user_note.as_deref()),
            Some("保持轻量")
        );
        // Partial update without slot/priority preserves original Aside & P1!
        assert_eq!(updated.slot, SurfaceSlot::Aside);
        assert_eq!(updated.priority, WorkspacePriority::P1);

        // Plan step toggle auto-completes when all steps done.
        let plan = upsert_workspace_item(
            dir.path(),
            UpsertWorkspaceInput {
                project_id: "p1".to_owned(),
                target_page: Some(SurfacePageId::ProjectsGovernance),
                kind: Some(WorkspaceItemKind::Plan),
                title: "补齐守卫测试".to_owned(),
                source_agent: "codex".to_owned(),
                plan: Some(PlanPayload {
                    goal: Some("0 违规".to_owned()),
                    steps: vec![PlanStepItem {
                        id: "s1".to_owned(),
                        title: "补齐单测".to_owned(),
                        done: false,
                        note: None,
                        owner_agent: Some("codex".to_owned()),
                    }],
                }),
                blocks: vec![SurfaceBlock::Actions {
                    items: vec![SurfaceAction {
                        label: "恶意动作".to_owned(),
                        intent: "exec_shell".to_owned(),
                        value: Some("rm -rf".to_owned()),
                        line: None,
                        variant: None,
                    }],
                }],
                ..UpsertWorkspaceInput::default()
            },
        )
        .unwrap();
        // Unsupported action intents are downgraded to safe copy_text.
        match &plan.blocks[0] {
            SurfaceBlock::Actions { items } => assert_eq!(items[0].intent, "copy_text"),
            _ => panic!("expected actions block"),
        }

        let done_plan = toggle_workspace_step(dir.path(), "p1", &plan.id, "s1", true).unwrap();
        assert_eq!(done_plan.status, WorkspaceItemStatus::Completed);

        let gov_only = query_workspace_items(
            dir.path(),
            &WorkspaceQueryFilter {
                project_id: Some("p1".to_owned()),
                target_page: Some(SurfacePageId::ProjectsGovernance),
                include_closed: true,
                ..WorkspaceQueryFilter::default()
            },
        );
        assert_eq!(gov_only.len(), 1);
        let stamp_before = mesh_data_revision_stamp(dir.path());
        assert!(stamp_before != 0);
        // Changing per-project review_sessions.json without touching last-activity.json updates revision stamp.
        let rev_dir = dir.path().join("mesh").join("p1");
        fs::create_dir_all(&rev_dir).unwrap();
        fs::write(rev_dir.join("review_sessions.json"), "[]").unwrap();
        let stamp_after = mesh_data_revision_stamp(dir.path());
        assert_ne!(stamp_before, stamp_after);

        // Schema contract guard: no invalid slot alias, exact tool total, exact icon allowlist.
        assert!(CUSTOM_SURFACE_SCHEMA_MD.contains("(55 Tools)"));
        assert!(CUSTOM_SURFACE_SCHEMA_MD.contains("Context, Governance & Storage (8)"));
        assert!(CUSTOM_SURFACE_SCHEMA_MD.contains("helm_check_rule_upsert"));
        assert!(CUSTOM_SURFACE_SCHEMA_MD.contains("helm_signals_list"));
        assert!(CUSTOM_SURFACE_SCHEMA_MD.contains("perf_evidence"));
        assert!(!CUSTOM_SURFACE_SCHEMA_MD.contains("\"primary\""));
        assert!(CUSTOM_SURFACE_SCHEMA_MD.contains("\"top\" | \"main\" | \"aside\""));
        assert!(CUSTOM_SURFACE_SCHEMA_MD.contains("alert-triangle"));
        assert!(!CUSTOM_SURFACE_SCHEMA_MD.contains("`radar`"));
        assert!(CUSTOM_SURFACE_SCHEMA_MD.contains("promotedLessonId?"));

        // Sanitize Phase 2 finding fields: bounds + NaN playback_rate guard
        let huge_finding = sanitize_finding(FindingPayload {
            selector: Some("a".repeat(2048)),
            component_stack: (0..12).map(|i| format!("Comp{i}-{}", "x".repeat(200))).collect(),
            viewport: Some("v".repeat(200)),
            before_after_ref: Some("r".repeat(2048)),
            playback_rate: Some(f64::NAN),
            promoted_lesson_id: Some("l".repeat(200)),
            ..Default::default()
        });
        assert!(huge_finding.selector.as_ref().unwrap().len() <= 256);
        assert_eq!(huge_finding.component_stack.len(), 8);
        assert!(huge_finding.component_stack[0].len() <= 64);
        assert!(huge_finding.viewport.as_ref().unwrap().len() <= 64);
        assert!(huge_finding.before_after_ref.as_ref().unwrap().len() <= 128);
        assert!(huge_finding.playback_rate.is_none());
    }
}
