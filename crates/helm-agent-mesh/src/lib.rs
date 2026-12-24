//! Helm Agent Mesh: independent review loop state machine, 7-dimension decision scorecard,
//! built-in + hot-reloadable community playbooks, Apple UI/Motion visual rubrics & DOM probe,
//! and secondary lightweight terminal/MCP directive helpers.

pub mod dispatcher;
pub mod models;
pub mod playbooks;
pub mod review_loop;
pub mod scorecard;

pub use dispatcher::{
    build_cleanup_mcp_directive, build_review_mcp_directive, open_agent_terminal, McpDirective,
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
    activity_log_path, compute_counts, delete_session, load_all_sessions, load_project_sessions,
    load_recent_activities, open_or_advance_round, record_activity, refresh_sessions_staleness,
    signoff_session, submit_ledger, submit_receipt, OpenReviewInput, SubmitLedgerInput,
};
pub use scorecard::evaluate_scorecard;
