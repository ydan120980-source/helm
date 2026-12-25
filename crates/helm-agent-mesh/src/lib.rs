//! Helm Agent Mesh: independent review loop state machine, 7-dimension decision scorecard,
//! built-in + hot-reloadable community playbooks, Apple UI/Motion visual rubrics & DOM probe,
//! and secondary lightweight terminal/MCP directive helpers.

pub mod dispatcher;
pub mod jsonc_edit;
pub mod mcp_adapters;
pub mod models;
pub mod playbooks;
pub mod review_loop;
pub mod scorecard;
pub mod store_io;
pub mod style_profile;
pub mod workspace_bus;

pub use dispatcher::{
    build_cleanup_mcp_directive, build_review_mcp_directive, open_agent_terminal, McpDirective,
};
pub use mcp_adapters::{
    clear_agent_config_override, inspect_agent_mcp_statuses_with_env, remove_custom_agent_adapter,
    set_agent_config_override, set_agent_hooks_with_env, set_agent_mcp_connection_with_env,
    upsert_custom_agent_adapter, AdapterPathOverride, AgentMcpStatus, ConfigFormat,
    CustomAgentAdapter, CustomMcpAdaptersFile, McpHealth, ResolveEnv,
};
pub use models::{
    now_iso, DomAuditMetrics, FindingStatus, FixReceiptItem, MeshActivityEvent, PlaybookEntry,
    ReviewCounts, ReviewFinding, ReviewProfile, ReviewRound, ReviewSession, ReviewSessionStatus,
    ReviewSeverity, ReviewSignoffRecord, ScorecardEvaluation, ScorecardInput, SignoffVerdict,
};
pub use playbooks::{
    builtin_playbooks, get_playbook, import_playbook_file, list_playbooks, user_playbooks_dir,
    APPLE_MOTION_RUBRIC_MD, DOM_AUDIT_PROBE_JS,
};
pub use review_loop::{
    activity_log_path, cancel_session, compute_counts, delete_session, load_all_sessions,
    load_project_sessions, load_recent_activities, open_or_advance_round, record_activity,
    refresh_sessions_staleness, signoff_session, submit_ledger, submit_receipt, OpenReviewInput,
    SubmitLedgerInput,
};
pub use scorecard::evaluate_scorecard;
pub use style_profile::{
    effective_style_profile, load_style_config, propose_style_profile, reset_style_profile,
    resolve_style_proposal, sanitize_style_profile, set_style_profile, CustomBlockPresentation,
    StyleConfigState, StyleDensity, StyleMode, StyleProfile, StyleProposal, StyleProposalStatus,
    StyleRadius, StyleSurface, NATIVE_STYLE_TOKENS_MD,
};
pub use workspace_bus::{
    delete_workspace_item, load_all_workspace_items, load_workspace_items,
    mesh_data_revision_stamp, query_workspace_items, respond_workspace_decision,
    toggle_workspace_step, update_workspace_item_status, upsert_workspace_item, ChecklistItem,
    ComparisonRow, ConsensusPayload, ConsensusToken, DecisionOption, DecisionPayload,
    FindingPayload, KvRow, ListItemDatum, MetricDatum, PlanPayload, PlanStepItem, StepDatum,
    SurfaceAction, SurfaceBlock, SurfacePageId, SurfaceSlot, TodoPayload, UpsertWorkspaceInput,
    WorkspaceItem, WorkspaceItemKind, WorkspaceItemStatus, WorkspacePriority,
    WorkspaceQueryFilter, CUSTOM_SURFACE_SCHEMA_MD,
};
