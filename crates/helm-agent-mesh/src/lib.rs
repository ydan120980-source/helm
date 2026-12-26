//! Helm Agent Mesh: independent review loop state machine, 7-dimension decision scorecard,
//! built-in + hot-reloadable community playbooks, Apple UI/Motion visual rubrics & DOM probe,
//! and secondary lightweight terminal/MCP directive helpers.

pub mod compare_studio;
pub mod custom_views;
pub mod dispatcher;
pub mod handoff;
pub mod health_signals;
pub mod jsonc_edit;
pub mod lessons;
pub mod mcp_adapters;
pub mod models;
pub mod perf_autopsy;
pub mod playbooks;
pub mod review_loop;
pub mod scorecard;
pub mod skills_pack;
pub mod store_io;
pub mod style_profile;
pub mod workspace_bus;

pub use compare_studio::{
    compare_sessions_path, delete_compare_session, load_compare_sessions,
    promote_finding_to_lesson, sanitize_playback_rate, submit_visual_annotation,
    upsert_compare_session, validate_local_preview_url, CompareLayoutMode, CompareSessionSpec,
    CompareViewportPreset, UpsertCompareSessionInput, VisualAnnotationInput,
    VisualAnnotationResult,
};
pub use custom_views::{
    confirm_custom_view, custom_views_path, delete_custom_view, discover_project_view_templates,
    get_custom_view, import_project_view_template, load_custom_views, sanitize_refresh_policy,
    sanitize_view_icon, set_custom_view_pin, upsert_custom_view, CustomViewSpec,
    UpsertCustomViewInput, ViewDataBinding, ViewDataSourceKind, ViewMount, ViewRefreshMode,
    ViewRefreshPolicy, ViewScope,
};
pub use dispatcher::{
    build_cleanup_mcp_directive, build_review_mcp_directive, open_agent_terminal, McpDirective,
};
pub use handoff::{
    build_handoff_bundle, redact_secrets, write_handoff_to_project, HandoffBuildInput,
    HandoffBundle, HandoffCounts, HandoffSections, HandoffSessionExcerpt,
    MAX_SESSION_EXCERPT_CHARS,
};
pub use health_signals::{
    ack_health_signal, format_hook_alert_banner, health_signals_path, hot_alerts_for_context,
    list_health_signals, load_health_signals_store, record_health_signal, sync_observed_signals,
    HealthSignal, HealthSignalInput, HealthSignalStore, HotAlertsSummary, SignalCategory,
    SignalSeverity,
};
pub use lessons::{
    add_lesson, delete_lesson, lessons_path, load_lessons, match_lessons_for_project,
    record_lesson_hit, AddLessonInput, LessonCategory, LessonEntry, LessonScope,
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
pub use perf_autopsy::{
    analyze_memory_slope, build_perf_evidence_cards, delete_perf_autopsy,
    dispatch_perf_evidence_to_agent, load_perf_autopsies, perf_autopsies_path, record_perf_autopsy,
    AntiBluffFlag, BackendPerfMetrics, FrontendPerfMetrics, MemoryAutopsySummary,
    MemoryLeakVerdict, MemorySamplePoint, PerfAutopsyRun, PerfDispatchResult, PerfDomain,
    PerfEvidenceCard, PerfEvidenceVerdict, PerfHotspot, PerfMetricDelta, PerfPhase,
    PerfProvenance, RecordPerfAutopsyInput,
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
pub use skills_pack::{
    builtin_skills, export_skills_to_dir, get_builtin_skill, inspect_cli_shim,
    inspect_skill_sync_targets_with_agents, inspect_skill_sync_targets_with_env, install_cli_shim,
    sync_skills_to_target_with_env,
    validate_helm_skill_id, BuiltinSkillEntry, CliShimStatus, SkillFileStatus, SkillSyncReport,
    SkillSyncTarget, SkillTargetFileState,
};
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
    FindingPayload, KvRow, ListItemDatum, MetricDatum, PlanPayload, PlanStepItem,
    ProgressItemDatum, StepDatum,
    SurfaceAction, SurfaceBlock, SurfacePageId, SurfaceSlot, TodoPayload, UpsertWorkspaceInput,
    WorkspaceItem, WorkspaceItemKind, WorkspaceItemStatus, WorkspacePriority,
    WorkspaceQueryFilter, CUSTOM_SURFACE_SCHEMA_MD,
};
