//! Built-in zero-dependency native Stdio MCP Server (`helm.exe --mcp-server`).
//!
//! Launches headlessly (zero WebView2, <20ms startup, ~5-10MB RSS) on demand when an external
//! Agent (Antigravity, Claude Code, Codex, OpenCode, Cursor, Gemini CLI, etc.) connects.
//! Exposes Helm's deterministic governance gates, static UI/Motion redlines, stale build
//! artifact audit/cleanup, 7-dimension scorecard, independent review-loop state machine,
//! built-in + hot-reloadable community playbooks, and non-invasive DOM audit probe.

use helm_agent_mesh::{
    cancel_session, delete_workspace_item, effective_style_profile, evaluate_scorecard,
    get_playbook, list_playbooks, load_all_sessions, load_all_workspace_items,
    load_project_sessions, load_style_config, load_workspace_items, open_or_advance_round,
    propose_style_profile, query_workspace_items, record_activity, signoff_session, submit_ledger,
    submit_receipt, update_workspace_item_status, upsert_workspace_item, DomAuditMetrics,
    FindingStatus, FixReceiptItem, OpenReviewInput, ReviewFinding, ReviewProfile, ReviewSeverity,
    ScorecardInput, StyleProfile, SubmitLedgerInput, SurfaceBlock, SurfacePageId, SurfaceSlot,
    UpsertWorkspaceInput, WorkspaceItemKind, WorkspaceItemStatus, WorkspacePriority,
    WorkspaceQueryFilter, APPLE_MOTION_RUBRIC_MD, CUSTOM_SURFACE_SCHEMA_MD, DOM_AUDIT_PROBE_JS,
    NATIVE_STYLE_TOKENS_MD,
};
use helm_governance::{
    collect_worktree_changes, evaluate_violations_with_approvals, inspect_toolchain_doctor,
    load_approvals, load_contract, load_policy_effective, GateTier, GovernanceScheduler,
};
use project_workspace::{
    clean_artifact_target, display_path, fast_git_summary, git_common_dir_fast,
    group_project_candidates, inspect_projects_storage, normalize_path, project_id_for_key,
    read_saved_roots, summarize_clean_results, worktree_id_for_path, StorageProjectInput,
    StorageWorktreeInput,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone)]
struct ResolvedProject {
    id: String,
    name: String,
    root: PathBuf,
    worktree_id: String,
    worktree_path: PathBuf,
    branch: Option<String>,
}

fn default_usage_dir() -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("HELM_MCP_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from)?;
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("dev.quotadock.reader").join("usage"))
}

fn discover_registered_projects(usage_dir: &Path) -> Vec<ResolvedProject> {
    let manual = read_saved_roots(&usage_dir.join("workspace-projects.json"));
    let inventory = read_saved_roots(&usage_dir.join("agent-projects.json"));
    let groups = group_project_candidates(manual, inventory, Vec::new());
    let mut out = Vec::new();
    for g in groups {
        let mut root = g.dirs[0].dir.clone();
        let id = project_id_for_key(&g.key);
        let mut branch = None;
        if let Some(cd) = g.common_dir.as_deref() {
            if let Some(fast) = fast_git_summary(cd, &root, &id) {
                if fast.root.is_dir() {
                    root = fast.root;
                }
                branch = fast.branch;
            }
        }
        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&id)
            .to_owned();
        let wt_id = worktree_id_for_path(&id, &root);
        out.push(ResolvedProject {
            id,
            name,
            worktree_id: wt_id,
            worktree_path: root.clone(),
            root,
            branch,
        });
    }
    out
}

fn resolve_target(
    usage_dir: &Path,
    project_id: Option<&str>,
    cwd: Option<&str>,
    worktree_id: Option<&str>,
) -> Result<ResolvedProject, String> {
    let explicit_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    let explicit_cwd = cwd.map(str::trim).filter(|s| !s.is_empty());
    let explicit_wt = worktree_id.map(str::trim).filter(|s| !s.is_empty());
    let projects = discover_registered_projects(usage_dir);

    if let Some(pid) = explicit_pid {
        if let Some(mut found) = projects
            .iter()
            .find(|p| p.id == pid || p.name.eq_ignore_ascii_case(pid))
            .cloned()
        {
            if let Some(wt) = explicit_wt {
                found.worktree_id = wt.to_owned();
            }
            return Ok(found);
        }
        // Fail closed when an explicit `project_id` is provided without a valid fallback `cwd`
        // so typoed or foreign IDs NEVER fall through to an unrelated registered project.
        if explicit_cwd.is_none() {
            return Err(format!("PROJECT_NOT_FOUND:{pid}"));
        }
    }

    if let Some(raw_cwd) = explicit_cwd {
        let cwd_path = PathBuf::from(raw_cwd);
        if !cwd_path.is_dir() {
            return Err("CWD_NOT_FOUND: pass an existing directory path".to_owned());
        }
        let norm_cwd = normalize_path(&cwd_path);
        let (_, common_dir) = git_common_dir_fast(&cwd_path);
        for mut p in projects {
            let norm_root = normalize_path(&p.root);
            if norm_cwd == norm_root || norm_cwd.starts_with(&format!("{norm_root}/")) {
                p.worktree_path = cwd_path.clone();
                p.worktree_id = explicit_wt
                    .map(str::to_owned)
                    .unwrap_or_else(|| worktree_id_for_path(&p.id, &cwd_path));
                return Ok(p);
            }
        }
        // Ad-hoc unregistered Vibe Coding directory: serve immediately without forcing UI setup.
        let key = common_dir
            .map(|c| format!("git:{}", normalize_path(Path::new(&c))))
            .unwrap_or_else(|| format!("dir:{norm_cwd}"));
        let id = project_id_for_key(&key);
        let name = cwd_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("workspace")
            .to_owned();
        let wt_id = explicit_wt
            .map(str::to_owned)
            .unwrap_or_else(|| worktree_id_for_path(&id, &cwd_path));
        return Ok(ResolvedProject {
            id,
            name,
            root: cwd_path.clone(),
            worktree_id: wt_id,
            worktree_path: cwd_path,
            branch: None,
        });
    }

    projects
        .into_iter()
        .next()
        .ok_or_else(|| "PROJECT_NOT_FOUND: pass `project_id` or `cwd`".to_owned())
}

/// Resolves a project target for Workspace Bus / Style tools.
/// - Registered projects or valid `cwd` resolve normally (ad-hoc `cwd` gets deterministic ID).
/// - If an explicit `project_id` matches an existing workspace store file or safe validated ad-hoc ID
///   (e.g. a `proj-*` hash returned earlier from `cwd`), allow reading/updating that isolated ID
///   without touching unrelated projects.
/// - Invalid/path-traversal/reserved `project_id` or missing `cwd` fails closed with an error.
fn resolve_workspace_target(
    usage_dir: &Path,
    project_id: Option<&str>,
    cwd: Option<&str>,
    worktree_id: Option<&str>,
) -> Result<ResolvedProject, String> {
    let explicit_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    let explicit_cwd = cwd.map(str::trim).filter(|s| !s.is_empty());

    match resolve_target(usage_dir, explicit_pid, explicit_cwd, worktree_id) {
        Ok(found) => Ok(found),
        Err(err) => {
            if explicit_cwd.is_some() {
                return Err(err);
            }
            let Some(pid) = explicit_pid else {
                return Err(err);
            };
            // Only allow an already-existing workspace store or valid ad-hoc project ID
            // after strict segment validation (blocks traversal & Windows reserved names).
            let safe_pid = helm_agent_mesh::store_io::validate_safe_segment(pid, true)
                .map_err(|_| format!("PROJECT_ID_INVALID:{pid}"))?;
            let existing_ws = !load_workspace_items(usage_dir, &safe_pid).is_empty();
            let existing_sess = !load_project_sessions(usage_dir, &safe_pid).is_empty();
            if existing_ws || existing_sess {
                return Ok(ResolvedProject {
                    id: safe_pid.clone(),
                    name: safe_pid.clone(),
                    root: PathBuf::new(),
                    worktree_id: worktree_id
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("main")
                        .to_owned(),
                    worktree_path: PathBuf::new(),
                    branch: None,
                });
            }
            Err(err)
        }
    }
}

fn resolve_optional_workspace_project_id(
    usage_dir: &Path,
    project_id: Option<&str>,
    cwd: Option<&str>,
    worktree_id: Option<&str>,
) -> Result<Option<String>, String> {
    let has_pid = project_id.map(str::trim).is_some_and(|s| !s.is_empty());
    let has_cwd = cwd.map(str::trim).is_some_and(|s| !s.is_empty());
    if !has_pid && !has_cwd {
        return Ok(None);
    }
    resolve_workspace_target(usage_dir, project_id, cwd, worktree_id).map(|t| Some(t.id))
}

fn dir_size_bounded(path: &Path, limit_files: usize) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if files >= limit_files {
                return (bytes, files);
            }
            let p = entry.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(p);
            } else if meta.is_file() {
                bytes = bytes.saturating_add(meta.len());
                files += 1;
            }
        }
    }
    (bytes, files)
}

fn resolve_target_for_session(
    usage_dir: &Path,
    session_id: &str,
    project_id: Option<&str>,
    cwd: Option<&str>,
    worktree_id: Option<&str>,
) -> Result<ResolvedProject, String> {
    if project_id.map(str::trim).is_some_and(|s| !s.is_empty())
        || cwd.map(str::trim).is_some_and(|s| !s.is_empty())
    {
        return resolve_workspace_target(usage_dir, project_id, cwd, worktree_id);
    }
    if let Some(session) = load_all_sessions(usage_dir)
        .into_iter()
        .find(|s| s.session_id == session_id)
    {
        let wt_path = PathBuf::from(&session.worktree_path);
        return Ok(ResolvedProject {
            id: session.project_id,
            name: session.project_name,
            root: wt_path.clone(),
            worktree_id: session.worktree_id,
            worktree_path: wt_path,
            branch: session.branch,
        });
    }
    Err(format!("REVIEW_SESSION_NOT_FOUND:{session_id}"))
}

fn is_safe_orphan_cargo_dir(p: &Path) -> bool {
    if !p.is_dir() {
        return false;
    }
    let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if !name.starts_with("helm-gov-cargo-") {
        return false;
    }
    let self_pid = std::process::id().to_string();
    let parts: Vec<&str> = name.split('-').collect();
    if parts.len() >= 5 && parts[parts.len() - 2] == self_pid {
        return false;
    }
    if let Ok(meta) = fs::metadata(p) {
        if let Ok(modified) = meta.modified() {
            if let Ok(age) = modified.elapsed() {
                if age.as_secs() < 600 {
                    return false;
                }
            }
        }
    }
    true
}

fn scan_orphan_gov_cargo_dirs() -> Vec<Value> {
    let temp_dir = std::env::temp_dir();
    let Ok(entries) = fs::read_dir(&temp_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !is_safe_orphan_cargo_dir(&p) {
            continue;
        }
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let (bytes, files) = dir_size_bounded(&p, 20_000);
        out.push(json!({
            "id": format!("orphan:{name}"),
            "name": name,
            "absPath": display_path(&p),
            "sizeBytes": bytes,
            "fileCount": files,
            "category": "build",
            "safeToDelete": true,
            "reason": "历史治理检查遗留的临时 Rust 编译目录",
        }));
    }
    out
}

fn tool_definitions() -> Value {
    let mut tools = json!([
        {
            "name": "helm_list_projects",
            "description": "List projects registered in Helm along with active branches, worktrees, and open review sessions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cwd": { "type": "string", "description": "Optional current working directory to highlight matching project." }
                }
            }
        },
        {
            "name": "helm_get_project_context",
            "description": "Fetch authoritative project context: active task contract, protected paths, recent governance gate status, REVIEW.md presence, and active review loop sessions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_doctor_inspect",
            "description": "Run read-only deterministic repository & toolchain doctor scan (detected stacks, installed linters/test runners, REVIEW.md / AGENTS.md / hooks readiness).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_run_checks",
            "description": "Run Helm deterministic code checks (quick | pre_commit | full, or a single check_id including builtin-ui-visual-audit) with honest five-state reporting and secret redaction.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "tier": { "type": "string", "enum": ["quick", "pre_commit", "full"] },
                    "check_id": { "type": "string", "description": "Optional single check id (e.g. builtin-ui-visual-audit, eslint, tsc, clippy, project-tests-rust)." },
                    "agent": { "type": "string", "description": "Caller agent name for activity feed." }
                }
            }
        },
        {
            "name": "helm_check_path_guard",
            "description": "Check before editing whether candidate relative paths touch protected files or violate the active task contract's allowed/forbidden path boundaries.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "paths": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["paths"]
            }
        },
        {
            "name": "helm_scan_stale_artifacts",
            "description": "Audit stale build artifacts, caches, and orphan governance cargo target dirs (target/, dist/, .next/, etc.) with size, idle days, and in-use process safety flags.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "scope": { "type": "string", "enum": ["project", "all"] }
                }
            }
        },
        {
            "name": "helm_clean_stale_artifacts",
            "description": "Safely clean stale non-source build artifacts. Defaults to dry_run=true preview; refuses in-use folders and source directories.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "scope": { "type": "string", "enum": ["project", "all"] },
                    "artifact_ids": { "type": "array", "items": { "type": "string" } },
                    "stale_only": { "type": "boolean", "description": "When artifact_ids omitted, target non-deps artifacts idle >= 7 days plus orphan temp dirs." },
                    "dry_run": { "type": "boolean", "default": true },
                    "agent": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_scorecard_evaluate",
            "description": "Evaluate 7-dimension Sprint Decision Scorecard (1-5 each) to determine Lite/Standard/Full mode, independent reviewer requirement, and pre-coding blockers.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "outcome_impact": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "project_value": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "verification_confidence": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "context_completeness": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "boundary_risk": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "reversibility": { "type": "integer", "minimum": 1, "maximum": 5 },
                    "scope_breadth": { "type": "integer", "minimum": 1, "maximum": 5 }
                },
                "required": ["outcome_impact", "project_value", "verification_confidence", "context_completeness", "boundary_risk", "reversibility", "scope_breadth"]
            }
        },
        {
            "name": "helm_review_open_round",
            "description": "Open a new independent review loop session (fast | frontend | backend | release | custom) or advance an existing session to the next verification round bound to current HEAD & dirty fingerprint.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "profile": { "type": "string", "enum": ["fast", "frontend", "backend", "release", "custom"] },
                    "playbook_id": { "type": "string" },
                    "title": { "type": "string" },
                    "goal": { "type": "string" },
                    "session_id": { "type": "string" },
                    "agent": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_review_submit_ledger",
            "description": "Submit an independent read-only reviewer's structured Fix Ledger (P0-P3 findings, DOM audit metrics, screenshots, verified/unverified scope) directly to Helm Code Checks. Automatically enforces P3 non-blocking & 2-round Same-Defect Fuse.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "session_id": { "type": "string" },
                    "reviewer_agent": { "type": "string" },
                    "findings": { "type": "array", "items": { "type": "object" } },
                    "verified_scope": { "type": "array", "items": { "type": "string" } },
                    "unverified_scope": { "type": "array", "items": { "type": "string" } },
                    "dom_audits": { "type": "array", "items": { "type": "object" } },
                    "screenshots": { "type": "array", "items": { "type": "string" } },
                    "summary": { "type": "string" }
                },
                "required": ["session_id"]
            }
        },
        {
            "name": "helm_review_submit_receipt",
            "description": "Submit Producer Fix Receipt for findings addressed in the current round (root-cause fix, sibling sweep, guard added, or dispute evidence) and transition session to awaiting re-verification.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "session_id": { "type": "string" },
                    "agent": { "type": "string" },
                    "receipts": { "type": "array", "items": { "type": "object" } }
                },
                "required": ["session_id", "receipts"]
            }
        },
        {
            "name": "helm_review_signoff",
            "description": "Verify zero open P0/P1/reopened/regression defects and fresh code fingerprint, then issue formal GO / CONDITIONAL GO / NO-GO signoff.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "session_id": { "type": "string" },
                    "signed_by": { "type": "string" },
                    "summary": { "type": "string" }
                },
                "required": ["session_id"]
            }
        }
    ]);
    let extra = json!([
        {
            "name": "helm_review_cancel",
            "description": "Cancel an open, waiting, or in-progress review session immediately.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "session_id": { "type": "string" },
                    "agent": { "type": "string" },
                    "reason": { "type": "string" }
                },
                "required": ["session_id"]
            }
        },
        {
            "name": "helm_workspace_upsert",
            "description": "Publish or update a structured Agent item or safe declarative custom UI module in Helm (finding, plan, decision, consensus, todo, or custom_block). Read helm://schema/custom-surface for full block schema.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Optional stable ID for idempotent updates" },
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "target_page": { "type": "string", "description": "projects.board | projects.governance | projects.storage (or reserved site pages)" },
                    "slot": { "type": "string", "enum": ["top", "main", "aside"] },
                    "kind": { "type": "string", "enum": ["finding", "plan", "decision", "consensus", "todo", "custom_block"] },
                    "title": { "type": "string" },
                    "summary": { "type": "string" },
                    "status": { "type": "string", "enum": ["active", "pending_human", "approved", "deferred", "rejected", "resolved", "completed", "cancelled", "archived"] },
                    "priority": { "type": "string", "enum": ["p0", "p1", "p2", "p3", "info"] },
                    "agent": { "type": "string" },
                    "session_ref": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "pinned": { "type": "boolean" },
                    "order": { "type": "integer" },
                    "finding": { "type": "object" },
                    "plan": { "type": "object" },
                    "decision": { "type": "object" },
                    "consensus": { "type": "object" },
                    "todo": { "type": "object" },
                    "blocks": { "type": "array", "items": { "type": "object" } }
                },
                "required": ["kind", "title"]
            }
        },
        {
            "name": "helm_workspace_batch_upsert",
            "description": "Batch publish or update multiple structured items/custom blocks (plans, decisions, findings, consensus, todos) in one MCP call.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "agent": { "type": "string" },
                    "items": { "type": "array", "items": { "type": "object" } }
                },
                "required": ["items"]
            }
        },
        {
            "name": "helm_workspace_query",
            "description": "Read back workspace items, including human approvals/rejections/notes on decisions and user-toggled plan/todo checklists.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "target_page": { "type": "string" },
                    "kind": { "type": "string" },
                    "include_closed": { "type": "boolean" },
                    "only_pending_human": { "type": "boolean" },
                    "updated_since": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_workspace_resolve",
            "description": "Update an existing workspace item's status (active, pending_human, approved, deferred, rejected, resolved, completed, cancelled, archived).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "id": { "type": "string" },
                    "status": { "type": "string", "enum": ["active", "pending_human", "approved", "deferred", "rejected", "resolved", "completed", "cancelled", "archived"] },
                    "agent": { "type": "string" }
                },
                "required": ["id", "status"]
            }
        },
        {
            "name": "helm_workspace_delete",
            "description": "Remove an obsolete workspace item or custom block by ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "helm_style_get",
            "description": "Read Helm's active native or custom UI StyleProfile and pending style proposals.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_style_propose",
            "description": "Propose a safe, token-based UI StyleProfile update (accent, density, radius, surfaceStyle/surface_style, customBlockStyle/custom_block_style) for human confirmation in Helm.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "title": { "type": "string" },
                    "rationale": { "type": "string" },
                    "agent": { "type": "string" },
                    "profile": {
                        "type": "object",
                        "properties": {
                            "mode": { "type": "string", "enum": ["native", "custom"] },
                            "accent": { "type": "string", "description": "native | graphite | cobalt | emerald | amber | violet | #rrggbb" },
                            "density": { "type": "string", "enum": ["comfortable", "compact"] },
                            "radius": { "type": "string", "enum": ["native", "crisp", "soft"] },
                            "surfaceStyle": { "type": "string", "enum": ["native", "hairline"] },
                            "surface_style": { "type": "string", "enum": ["native", "hairline"] },
                            "customBlockStyle": { "type": "string", "enum": ["native_hairline", "native_card", "minimal_inline"] },
                            "custom_block_style": { "type": "string", "enum": ["native_hairline", "native_card", "minimal_inline"] },
                            "label": { "type": "string" }
                        }
                    }
                },
                "required": ["title", "profile"]
            }
        }
    ]);
    if let (Some(a), Some(b)) = (tools.as_array_mut(), extra.as_array()) {
        a.extend(b.iter().cloned());
    }
    tools
}

fn resource_definitions(usage_dir: &Path) -> Value {
    let mut resources = vec![
        json!({
            "uri": "helm://board/summary",
            "name": "Helm Agent Board Summary",
            "description": "Cross-project active review loops, recent MCP/Hook activities, and registered workspaces.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "helm://playbooks",
            "name": "Helm Playbooks Catalog",
            "description": "Index of built-in review loops and user/community hot-loaded playbooks.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "helm://visual/apple-motion-rubric",
            "name": "Apple UI / Motion / Typography / Hover Rubric",
            "description": "Strict frontend visual smoothness, physical spring table, typography scale, and zero-shift hover rules.",
            "mimeType": "text/markdown"
        }),
        json!({
            "uri": "helm://visual/dom-audit.js",
            "name": "Non-Invasive DOM Visual Audit Probe",
            "description": "Runnable JavaScript snippet for Playwright/DevTools measuring 8 hard layout, clipping, motion, and typography metrics.",
            "mimeType": "application/javascript"
        }),
        json!({
            "uri": "helm://schema/custom-surface",
            "name": "Helm Custom Surface & Knowledge Bus Schema",
            "description": "Self-describing protocol for publishing findings, plans, decisions, consensus styles, todos, and safe declarative Kit UI blocks to Helm pages.",
            "mimeType": "text/markdown"
        }),
        json!({
            "uri": "helm://style/native-tokens",
            "name": "Helm Native UI Style & Kit Tokens",
            "description": "Helm's native design system tokens, radii, motion curves, and customizable StyleProfile fields.",
            "mimeType": "text/markdown"
        }),
        json!({
            "uri": "helm://workspace/all/state",
            "name": "Helm All Projects Workspace State",
            "description": "Current cross-project workspace items (decisions, plans, todos, findings, consensus, custom blocks) and active global StyleProfile.",
            "mimeType": "application/json"
        }),
    ];
    let mut seen_uris: std::collections::HashSet<String> = resources
        .iter()
        .filter_map(|r| r.get("uri").and_then(Value::as_str).map(str::to_owned))
        .collect();
    for pb in list_playbooks(usage_dir, None) {
        if !seen_uris.insert(pb.mcp_uri.clone()) {
            continue;
        }
        resources.push(json!({
            "uri": pb.mcp_uri,
            "name": pb.title,
            "description": pb.description,
            "mimeType": "text/markdown"
        }));
    }
    Value::Array(resources)
}

fn resource_template_definitions() -> Value {
    json!([
        {
            "uriTemplate": "helm://workspace/{project_id}/state",
            "name": "Project Workspace State & Style",
            "description": "Structured workspace items (decisions, plans, todos, findings, consensus, custom blocks) and effective StyleProfile for one project (or `all`).",
            "mimeType": "application/json"
        },
        {
            "uriTemplate": "helm://playbooks/{playbook_id}",
            "name": "Helm Playbook Markdown",
            "description": "Built-in or user/community hot-loaded playbook document by ID.",
            "mimeType": "text/markdown"
        },
        {
            "uriTemplate": "helm://projects/{project_id}/worktrees/{worktree_id}/ledger",
            "name": "Worktree Review Ledger",
            "description": "Independent review sessions and findings ledger for a project worktree.",
            "mimeType": "application/json"
        }
    ])
}

fn prompt_definitions() -> Value {
    json!([
        {
            "name": "helm-review-frontend",
            "description": "Launch a strict read-only frontend UI / Motion / Typography / Hover independent review loop using Helm MCP + Apple rubric + dom-audit.js.",
            "arguments": [
                { "name": "cwd", "description": "Target repository or worktree path", "required": false },
                { "name": "goal", "description": "Focus area or user feedback to audit", "required": false }
            ]
        },
        {
            "name": "helm-review-release",
            "description": "Run the 7-gate independent release sign-off audit (GO / CONDITIONAL GO / NO-GO) coordinated via Helm MCP.",
            "arguments": [
                { "name": "cwd", "description": "Target repository path", "required": false }
            ]
        },
        {
            "name": "helm-review-backend",
            "description": "Run a 6-dimension backend/CLI/MCP/concurrency independent audit coordinated via Helm MCP.",
            "arguments": [
                { "name": "cwd", "description": "Target repository path", "required": false }
            ]
        },
        {
            "name": "helm-review-fast",
            "description": "Run a fast 2-round diff-scoped review loop for hotfixes and small incremental changes.",
            "arguments": [
                { "name": "cwd", "description": "Target repository path", "required": false }
            ]
        },
        {
            "name": "helm-vibe-cleanup",
            "description": "Run beginner-friendly Vibe Coding health check + stale build artifact scan and safe 2-step cleanup.",
            "arguments": [
                { "name": "cwd", "description": "Target repository path", "required": false }
            ]
        },
        {
            "name": "helm-plan-sprint",
            "description": "Run the 7-dimension Decision Scorecard and propose a bounded Task Contract before writing code.",
            "arguments": [
                { "name": "goal", "description": "Task goal to evaluate", "required": false }
            ]
        }
    ])
}

fn parse_profile(raw: Option<&str>) -> ReviewProfile {
    match raw.unwrap_or("fast").to_ascii_lowercase().as_str() {
        "frontend" | "ui" | "visual" => ReviewProfile::Frontend,
        "backend" => ReviewProfile::Backend,
        "release" => ReviewProfile::Release,
        "custom" => ReviewProfile::Custom,
        _ => ReviewProfile::Fast,
    }
}

fn parse_severity(raw: Option<&str>) -> ReviewSeverity {
    match raw.unwrap_or("P1").to_ascii_uppercase().as_str() {
        "P0" | "CRITICAL" | "BLOCKER" => ReviewSeverity::P0,
        "P1" | "HIGH" | "MAJOR" => ReviewSeverity::P1,
        "P2" | "MEDIUM" | "MINOR" => ReviewSeverity::P2,
        _ => ReviewSeverity::P3,
    }
}

fn parse_finding_status(raw: Option<&str>) -> FindingStatus {
    match raw.unwrap_or("open").to_ascii_lowercase().as_str() {
        "fixed_pending_verify" | "fixed" => FindingStatus::FixedPendingVerify,
        "verified_closed" | "closed" | "resolved" => FindingStatus::VerifiedClosed,
        "reopened" => FindingStatus::Reopened,
        "disputed" => FindingStatus::Disputed,
        "wontfix" => FindingStatus::Wontfix,
        _ => FindingStatus::Open,
    }
}

fn execute_tool(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    let project_id = args.get("project_id").or_else(|| args.get("projectId")).and_then(Value::as_str);
    let cwd = args.get("cwd").and_then(Value::as_str);
    let worktree_id = args.get("worktree_id").or_else(|| args.get("worktreeId")).and_then(Value::as_str);
    let actor = args
        .get("agent")
        .or_else(|| args.get("reviewer_agent"))
        .or_else(|| args.get("signed_by"))
        .and_then(Value::as_str)
        .unwrap_or("mcp-agent");

    match name {
        "helm_list_projects" => {
            let projects = discover_registered_projects(usage_dir);
            let sessions = load_all_sessions(usage_dir);
            let mut active_by_project: HashMap<String, usize> = HashMap::new();
            for s in &sessions {
                if !matches!(
                    s.status,
                    helm_agent_mesh::ReviewSessionStatus::SignedOff
                        | helm_agent_mesh::ReviewSessionStatus::Cancelled
                ) {
                    *active_by_project.entry(s.project_id.clone()).or_default() += 1;
                }
            }
            let items: Vec<Value> = projects
                .into_iter()
                .map(|p| {
                    let active_reviews = active_by_project.get(&p.id).copied().unwrap_or(0);
                    json!({
                        "projectId": p.id,
                        "name": p.name,
                        "root": display_path(&p.root),
                        "worktreeId": p.worktree_id,
                        "branch": p.branch,
                        "activeReviews": active_reviews,
                    })
                })
                .collect();
            Ok(json!({ "projects": items, "total": items.len() }))
        }
        "helm_get_project_context" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let state = scheduler.inspect_state(
                usage_dir,
                &target.id,
                &target.worktree_id,
                &target.worktree_path,
            );
            let sessions = load_project_sessions(usage_dir, &target.id);
            let review_md_excerpt = state
                .doctor
                .docs
                .review_md_path
                .as_deref()
                .and_then(|rel| fs::read_to_string(target.worktree_path.join(rel)).ok())
                .map(|s| s.chars().take(2400).collect::<String>());
            Ok(json!({
                "project": {
                    "id": target.id,
                    "name": target.name,
                    "worktreeId": target.worktree_id,
                    "worktreePath": display_path(&target.worktree_path),
                    "branch": state.branch,
                    "headSha": state.head_sha,
                    "dirtyFingerprint": state.dirty_fingerprint,
                    "trusted": state.trusted,
                },
                "contract": state.contract,
                "policy": state.policy,
                "liveViolations": state.live_violations,
                "circuitBreaker": state.circuit_breaker,
                "latestRun": state.latest_run,
                "reviewMdExcerpt": review_md_excerpt,
                "activeReviewSessions": sessions.into_iter().take(6).collect::<Vec<_>>(),
            }))
        }
        "helm_doctor_inspect" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let doctor = inspect_toolchain_doctor(&target.id, &target.worktree_path);
            Ok(serde_json::to_value(doctor).unwrap_or_else(|_| json!({})))
        }
        "helm_run_checks" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let entry = if let Some(cid) = args.get("check_id").or_else(|| args.get("checkId")).and_then(Value::as_str) {
                scheduler.run_single_check(
                    usage_dir,
                    &target.id,
                    &target.worktree_id,
                    &target.worktree_path,
                    cid,
                )?
            } else {
                let tier = match args.get("tier").and_then(Value::as_str).unwrap_or("quick") {
                    "pre_commit" | "pre-commit" => GateTier::PreCommit,
                    "full" => GateTier::Full,
                    _ => GateTier::Quick,
                };
                scheduler.run_gates(
                    usage_dir,
                    &target.id,
                    &target.worktree_id,
                    &target.worktree_path,
                    tier,
                )?
            };
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "run_checks",
                &format!("运行 {}：{}", target.name, entry.verdict_label),
                Some(&target.id),
                None,
                Some(match entry.overall_status {
                    helm_governance::OverallStatus::Pass => "ok",
                    helm_governance::OverallStatus::Partial => "warn",
                    _ => "error",
                }),
            );
            Ok(serde_json::to_value(entry).unwrap_or_else(|_| json!({})))
        }
        "helm_check_path_guard" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let paths: Vec<(String, String)> = args
                .get("paths")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|p| (p.replace('\\', "/"), "planned".to_owned()))
                        .collect()
                })
                .unwrap_or_default();
            let policy = load_policy_effective(usage_dir, &target.id, &target.worktree_path);
            let contract = load_contract(usage_dir, &target.id, &target.worktree_id);
            let approvals = load_approvals(usage_dir, &target.id);
            let eval = evaluate_violations_with_approvals(
                &target.worktree_path,
                &target.worktree_id,
                &paths,
                &policy,
                contract.as_ref(),
                &approvals,
            );
            Ok(json!({
                "allowed": eval.active.is_empty(),
                "violations": eval.active,
                "approved": eval.approved,
                "protectedPaths": policy.protected_paths,
                "contractAllowedPaths": contract.as_ref().map(|c| &c.allowed_paths),
                "contractForbiddenPaths": contract.as_ref().map(|c| &c.forbidden_paths),
            }))
        }
        "helm_scan_stale_artifacts" => {
            let scope = args.get("scope").and_then(Value::as_str).unwrap_or("project");
            let projects = if scope == "all" {
                discover_registered_projects(usage_dir)
            } else {
                vec![resolve_target(usage_dir, project_id, cwd, worktree_id)?]
            };
            let inputs: Vec<StorageProjectInput> = projects
                .iter()
                .map(|p| StorageProjectInput {
                    project_id: p.id.clone(),
                    project_name: p.name.clone(),
                    is_git: p.worktree_path.join(".git").exists(),
                    worktrees: vec![StorageWorktreeInput {
                        id: p.worktree_id.clone(),
                        name: p.name.clone(),
                        path: p.worktree_path.clone(),
                        branch: p.branch.clone(),
                        is_main: true,
                    }],
                })
                .collect();
            let scan = inspect_projects_storage(&inputs, scope);
            let orphans = scan_orphan_gov_cargo_dirs();
            let orphan_bytes: u64 = orphans
                .iter()
                .filter_map(|o| o.get("sizeBytes").and_then(Value::as_u64))
                .sum();
            Ok(json!({
                "scope": scope,
                "totalBytes": scan.total_bytes + orphan_bytes,
                "reclaimableBytes": scan.reclaimable_bytes + orphan_bytes,
                "staleBuildBytes": scan.stale_build_bytes + orphan_bytes,
                "groups": scan.groups,
                "orphanTempCargoDirs": orphans,
                "sharedCaches": scan.shared_caches,
            }))
        }
        "helm_clean_stale_artifacts" => {
            let dry_run = args.get("dry_run").or_else(|| args.get("dryRun")).and_then(Value::as_bool).unwrap_or(true);
            let scope = args.get("scope").and_then(Value::as_str).unwrap_or("project");
            let stale_only = args.get("stale_only").or_else(|| args.get("staleOnly")).and_then(Value::as_bool).unwrap_or(true);
            let requested_ids: Vec<String> = args
                .get("artifact_ids")
                .or_else(|| args.get("artifactIds"))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default();

            let projects = if scope == "all" {
                discover_registered_projects(usage_dir)
            } else {
                vec![resolve_target(usage_dir, project_id, cwd, worktree_id)?]
            };
            let inputs: Vec<StorageProjectInput> = projects
                .iter()
                .map(|p| StorageProjectInput {
                    project_id: p.id.clone(),
                    project_name: p.name.clone(),
                    is_git: p.worktree_path.join(".git").exists(),
                    worktrees: vec![StorageWorktreeInput {
                        id: p.worktree_id.clone(),
                        name: p.name.clone(),
                        path: p.worktree_path.clone(),
                        branch: p.branch.clone(),
                        is_main: true,
                    }],
                })
                .collect();
            let scan = inspect_projects_storage(&inputs, scope);
            let orphans = scan_orphan_gov_cargo_dirs();

            let mut matched_artifacts = Vec::new();
            for g in &scan.groups {
                for art in &g.artifacts {
                    if art.in_use {
                        continue;
                    }
                    let selected = if !requested_ids.is_empty() {
                        requested_ids.iter().any(|id| id == &art.id)
                    } else if stale_only {
                        art.idle_days >= 7 && art.category != project_workspace::ArtifactCategory::Deps
                    } else {
                        art.category != project_workspace::ArtifactCategory::Deps
                    };
                    if selected {
                        matched_artifacts.push((g.worktree_path.clone(), art.clone()));
                    }
                }
            }
            let matched_orphans: Vec<Value> = orphans
                .into_iter()
                .filter(|o| {
                    let oid = o.get("id").and_then(Value::as_str).unwrap_or("");
                    requested_ids.is_empty() || requested_ids.iter().any(|id| id == oid)
                })
                .collect();

            if dry_run {
                let preview_bytes: u64 = matched_artifacts.iter().map(|(_, a)| a.size_bytes).sum::<u64>()
                    + matched_orphans.iter().filter_map(|o| o.get("sizeBytes").and_then(Value::as_u64)).sum::<u64>();
                return Ok(json!({
                    "dryRun": true,
                    "wouldCleanCount": matched_artifacts.len() + matched_orphans.len(),
                    "wouldFreeBytes": preview_bytes,
                    "artifacts": matched_artifacts.iter().map(|(_, a)| a).collect::<Vec<_>>(),
                    "orphanTempCargoDirs": matched_orphans,
                    "nextStep": "向用户确认后，传入 dry_run=false 执行安全清理。",
                }));
            }

            let mut results = Vec::new();
            for (wt_path, art) in &matched_artifacts {
                let wt = Path::new(wt_path);
                results.push(clean_artifact_target(
                    &art.project_id,
                    &art.worktree_id,
                    wt,
                    &art.rel_path,
                    wt.join(".git").exists(),
                ));
            }
            let mut summary = summarize_clean_results(results);
            let mut orphan_freed = 0u64;
            let mut orphan_deleted = 0usize;
            for o in &matched_orphans {
                if let Some(abs) = o.get("absPath").and_then(Value::as_str) {
                    let p = Path::new(abs);
                    if p.file_name().and_then(|s| s.to_str()).is_some_and(|n| n.starts_with("helm-gov-cargo-")) {
                        if fs::remove_dir_all(p).is_ok() {
                            orphan_deleted += 1;
                            orphan_freed += o.get("sizeBytes").and_then(Value::as_u64).unwrap_or(0);
                        }
                    }
                }
            }
            summary.freed_bytes += orphan_freed;
            summary.deleted_count += orphan_deleted;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "clean_artifacts",
                &format!(
                    "安全清理 {} 个过期构建产物，释放 {:.1} MiB",
                    summary.deleted_count,
                    summary.freed_bytes as f64 / (1024.0 * 1024.0)
                ),
                project_id,
                None,
                Some("ok"),
            );
            Ok(serde_json::to_value(summary).unwrap_or_else(|_| json!({})))
        }
        "helm_scorecard_evaluate" => {
            let get_u8 = |k: &str| args.get(k).and_then(Value::as_u64).unwrap_or(3) as u8;
            let eval = evaluate_scorecard(&ScorecardInput {
                outcome_impact: get_u8("outcome_impact"),
                project_value: get_u8("project_value"),
                verification_confidence: get_u8("verification_confidence"),
                context_completeness: get_u8("context_completeness"),
                boundary_risk: get_u8("boundary_risk"),
                reversibility: get_u8("reversibility"),
                scope_breadth: get_u8("scope_breadth"),
            });
            Ok(serde_json::to_value(eval).unwrap_or_else(|_| json!({})))
        }
        "helm_review_open_round" => {
            let sid = args
                .get("session_id")
                .or_else(|| args.get("sessionId"))
                .and_then(Value::as_str);
            let target = match sid {
                Some(id) if !id.trim().is_empty() => {
                    resolve_target_for_session(usage_dir, id, project_id, cwd, worktree_id)?
                }
                _ => resolve_target(usage_dir, project_id, cwd, worktree_id)?,
            };
            let changes = collect_worktree_changes(&target.worktree_path, None);
            let profile = parse_profile(args.get("profile").and_then(Value::as_str));
            let session = open_or_advance_round(
                usage_dir,
                OpenReviewInput {
                    project_id: &target.id,
                    project_name: &target.name,
                    worktree_id: &target.worktree_id,
                    worktree_path: &display_path(&target.worktree_path),
                    branch: changes.branch.as_deref().or(target.branch.as_deref()),
                    profile,
                    playbook_id: args.get("playbook_id").or_else(|| args.get("playbookId")).and_then(Value::as_str),
                    title: args.get("title").and_then(Value::as_str),
                    goal: args.get("goal").and_then(Value::as_str),
                    session_id: sid,
                    subject_sha: changes.head_sha.as_deref(),
                    dirty_fingerprint: &changes.dirty_fingerprint,
                    actor,
                },
            )?;
            let playbook = get_playbook(usage_dir, Some(&target.root), &session.playbook_id);
            Ok(json!({
                "session": session,
                "changedFiles": changes.changed_files.into_iter().take(80).collect::<Vec<_>>(),
                "playbookUri": format!("helm://playbooks/{}", session.playbook_id),
                "playbookExcerpt": playbook.map(|p| p.content),
            }))
        }
        "helm_review_submit_ledger" => {
            let session_id = args
                .get("session_id")
                .or_else(|| args.get("sessionId"))
                .and_then(Value::as_str)
                .ok_or_else(|| "SESSION_ID_REQUIRED".to_owned())?
                .to_owned();
            let target = resolve_target_for_session(usage_dir, &session_id, project_id, cwd, worktree_id)?;
            let findings: Vec<ReviewFinding> = args
                .get("findings")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .take(100)
                        .enumerate()
                        .map(|(i, v)| ReviewFinding {
                            id: v.get("id").and_then(Value::as_str).map(str::to_owned).unwrap_or_else(|| format!("F-{:02}", i + 1)),
                            severity: parse_severity(v.get("severity").and_then(Value::as_str)),
                            dimension: v.get("dimension").and_then(Value::as_str).unwrap_or("general").to_owned(),
                            file: v.get("file").and_then(Value::as_str).map(str::to_owned),
                            line: v.get("line").and_then(Value::as_u64).map(|n| n as u32),
                            viewport: v.get("viewport").and_then(Value::as_str).map(str::to_owned),
                            theme: v.get("theme").and_then(Value::as_str).map(str::to_owned),
                            title: v.get("title").and_then(Value::as_str).unwrap_or("未命名发现").to_owned(),
                            observed: v.get("observed").and_then(Value::as_str).unwrap_or("").to_owned(),
                            expected: v.get("expected").and_then(Value::as_str).unwrap_or("").to_owned(),
                            acceptance: v.get("acceptance").and_then(Value::as_str).map(str::to_owned),
                            screenshot_path: v.get("screenshot_path").or_else(|| v.get("screenshotPath")).and_then(Value::as_str).map(str::to_owned),
                            status: parse_finding_status(v.get("status").and_then(Value::as_str)),
                            is_regression: v.get("is_regression").or_else(|| v.get("isRegression")).and_then(Value::as_bool).unwrap_or(false),
                            dispute_reason: None,
                            root_cause_fix: None,
                            sibling_sweep: None,
                            guard_added: None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let str_vec = |k1: &str, k2: &str| -> Vec<String> {
                args.get(k1)
                    .or_else(|| args.get(k2))
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                    .unwrap_or_default()
            };
            let dom_audits: Vec<DomAuditMetrics> = args
                .get("dom_audits")
                .or_else(|| args.get("domAudits"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| serde_json::from_value::<DomAuditMetrics>(v.clone()).ok())
                        .collect()
                })
                .unwrap_or_default();
            let session = submit_ledger(
                usage_dir,
                SubmitLedgerInput {
                    project_id: target.id,
                    session_id,
                    reviewer_agent: actor.to_owned(),
                    findings,
                    verified_scope: str_vec("verified_scope", "verifiedScope"),
                    unverified_scope: str_vec("unverified_scope", "unverifiedScope"),
                    dom_audits,
                    screenshots: str_vec("screenshots", "screenshots"),
                    summary: args.get("summary").and_then(Value::as_str).map(str::to_owned),
                },
            )?;
            Ok(serde_json::to_value(session).unwrap_or_else(|_| json!({})))
        }
        "helm_review_submit_receipt" => {
            let session_id = args
                .get("session_id")
                .or_else(|| args.get("sessionId"))
                .and_then(Value::as_str)
                .ok_or_else(|| "SESSION_ID_REQUIRED".to_owned())?;
            let target = resolve_target_for_session(usage_dir, session_id, project_id, cwd, worktree_id)?;
            let receipts: Vec<FixReceiptItem> = args
                .get("receipts")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|v| FixReceiptItem {
                            finding_id: v.get("finding_id").or_else(|| v.get("findingId")).and_then(Value::as_str).unwrap_or("").to_owned(),
                            disposition: v.get("disposition").and_then(Value::as_str).unwrap_or("fixed").to_owned(),
                            summary: v.get("summary").and_then(Value::as_str).unwrap_or("").to_owned(),
                            sibling_sweep: v.get("sibling_sweep").or_else(|| v.get("siblingSweep")).and_then(Value::as_str).map(str::to_owned),
                            guard_added: v.get("guard_added").or_else(|| v.get("guardAdded")).and_then(Value::as_str).map(str::to_owned),
                            evidence: v.get("evidence").and_then(Value::as_str).map(str::to_owned),
                        })
                        .filter(|r| !r.finding_id.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let changes = collect_worktree_changes(&target.worktree_path, None);
            let session = submit_receipt(
                usage_dir,
                &target.id,
                session_id,
                actor,
                receipts,
                changes.head_sha.as_deref(),
                &changes.dirty_fingerprint,
            )?;
            Ok(serde_json::to_value(session).unwrap_or_else(|_| json!({})))
        }
        "helm_review_signoff" => {
            let session_id = args
                .get("session_id")
                .or_else(|| args.get("sessionId"))
                .and_then(Value::as_str)
                .ok_or_else(|| "SESSION_ID_REQUIRED".to_owned())?;
            let target = resolve_target_for_session(usage_dir, session_id, project_id, cwd, worktree_id)?;
            let summary = args.get("summary").and_then(Value::as_str).unwrap_or("已完成独立复验");
            let changes = collect_worktree_changes(&target.worktree_path, None);
            let session = signoff_session(
                usage_dir,
                &target.id,
                session_id,
                actor,
                summary,
                changes.head_sha.as_deref(),
                &changes.dirty_fingerprint,
            )?;
            Ok(serde_json::to_value(session).unwrap_or_else(|_| json!({})))
        }
        "helm_review_cancel" => {
            let session_id = args
                .get("session_id")
                .or_else(|| args.get("sessionId"))
                .and_then(Value::as_str)
                .ok_or_else(|| "SESSION_ID_REQUIRED".to_owned())?;
            let target = resolve_target_for_session(usage_dir, session_id, project_id, cwd, worktree_id)?;
            let reason = args.get("reason").and_then(Value::as_str);
            let session = cancel_session(usage_dir, &target.id, session_id, actor, reason)?;
            Ok(serde_json::to_value(session).unwrap_or_else(|_| json!({})))
        }
        "helm_workspace_upsert" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let item = upsert_from_mcp_value(usage_dir, &target, args, actor)?;
            Ok(serde_json::to_value(item).unwrap_or_else(|_| json!({})))
        }
        "helm_workspace_batch_upsert" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let list = args
                .get("items")
                .and_then(Value::as_array)
                .ok_or_else(|| "ITEMS_ARRAY_REQUIRED".to_owned())?;
            let mut out = Vec::with_capacity(list.len());
            for entry in list.iter().take(40) {
                out.push(upsert_from_mcp_value(usage_dir, &target, entry, actor)?);
            }
            Ok(json!({ "count": out.len(), "items": out }))
        }
        "helm_workspace_query" => {
            let resolved_pid =
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?;
            let target_page = match args
                .get("target_page")
                .or_else(|| args.get("targetPage"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => Some(
                    SurfacePageId::parse_loose(raw)
                        .ok_or_else(|| format!("INVALID_TARGET_PAGE:{raw}"))?,
                ),
                None => None,
            };
            let kind = match args
                .get("kind")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => Some(
                    WorkspaceItemKind::parse_loose(raw)
                        .ok_or_else(|| format!("INVALID_KIND:{raw}"))?,
                ),
                None => None,
            };
            let items = query_workspace_items(
                usage_dir,
                &WorkspaceQueryFilter {
                    project_id: resolved_pid,
                    target_page,
                    kind,
                    include_closed: args
                        .get("include_closed")
                        .or_else(|| args.get("includeClosed"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    only_pending_human: args
                        .get("only_pending_human")
                        .or_else(|| args.get("onlyPendingHuman"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    updated_since: args
                        .get("updated_since")
                        .or_else(|| args.get("updatedSince"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                },
            );
            Ok(json!({ "count": items.len(), "items": items }))
        }
        "helm_workspace_resolve" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "ITEM_ID_REQUIRED".to_owned())?;
            let status = WorkspaceItemStatus::parse_loose(args.get("status").and_then(Value::as_str))
                .ok_or_else(|| "INVALID_STATUS".to_owned())?;
            let item = update_workspace_item_status(usage_dir, &target.id, id, status, actor)?;
            Ok(serde_json::to_value(item).unwrap_or_else(|_| json!({})))
        }
        "helm_workspace_delete" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "ITEM_ID_REQUIRED".to_owned())?;
            let removed = delete_workspace_item(usage_dir, &target.id, id)?;
            Ok(json!({ "removed": removed, "id": id }))
        }
        "helm_style_get" => {
            let pid =
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?;
            let active = effective_style_profile(usage_dir, pid.as_deref());
            let config = load_style_config(usage_dir);
            Ok(json!({
                "effective": active,
                "config": config,
                "tokensUri": "helm://style/native-tokens"
            }))
        }
        "helm_style_propose" => {
            let pid =
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?;
            let title = args
                .get("title")
                .and_then(Value::as_str)
                .ok_or_else(|| "STYLE_PROPOSAL_TITLE_REQUIRED".to_owned())?;
            let rationale = args.get("rationale").and_then(Value::as_str);
            let raw_profile = args
                .get("profile")
                .ok_or_else(|| "STYLE_PROFILE_REQUIRED".to_owned())?;
            if !raw_profile.is_object() {
                return Err("INVALID_STYLE_PROFILE: `profile` must be an object".to_owned());
            }
            if let Some(raw_accent) = raw_profile.get("accent").and_then(Value::as_str) {
                let trimmed = raw_accent.trim();
                let lower = trimmed.to_ascii_lowercase();
                let valid_preset = matches!(
                    lower.as_str(),
                    "native" | "graphite" | "cobalt" | "emerald" | "amber" | "violet"
                );
                let valid_hex = trimmed.len() == 7
                    && trimmed.starts_with('#')
                    && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit());
                if !trimmed.is_empty() && !valid_preset && !valid_hex {
                    return Err("INVALID_STYLE_ACCENT: use preset or #rrggbb".to_owned());
                }
            }
            let profile: StyleProfile = serde_json::from_value(raw_profile.clone())
                .map_err(|e| format!("INVALID_STYLE_PROFILE:{e}"))?;
            let proposal = propose_style_profile(usage_dir, pid.as_deref(), title, rationale, actor, profile)?;
            Ok(serde_json::to_value(proposal).unwrap_or_else(|_| json!({})))
        }
        _ => Err(format!("UNKNOWN_TOOL:{name}")),
    }
}

fn parse_opt_typed<T: serde::de::DeserializeOwned>(
    v: &Value,
    key: &str,
) -> Result<Option<T>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(raw) => serde_json::from_value::<T>(raw.clone())
            .map(Some)
            .map_err(|_| format!("INVALID_PAYLOAD:{key}")),
    }
}

fn upsert_from_mcp_value(
    usage_dir: &Path,
    target: &ResolvedProject,
    v: &Value,
    default_actor: &str,
) -> Result<helm_agent_mesh::WorkspaceItem, String> {
    let source_agent = v
        .get("agent")
        .or_else(|| v.get("sourceAgent"))
        .or_else(|| v.get("source_agent"))
        .and_then(Value::as_str)
        .unwrap_or(default_actor)
        .to_owned();
    let slot = v
        .get("slot")
        .and_then(Value::as_str)
        .map(|s| SurfaceSlot::parse_loose(Some(s)));
    let priority = v
        .get("priority")
        .and_then(Value::as_str)
        .map(|p| WorkspacePriority::parse_loose(Some(p)));
    let target_page = match v
        .get("target_page")
        .or_else(|| v.get("targetPage"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(
            SurfacePageId::parse_loose(raw)
                .ok_or_else(|| format!("INVALID_TARGET_PAGE:{raw}"))?,
        ),
        None => None,
    };
    let kind = match v
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(
            WorkspaceItemKind::parse_loose(raw).ok_or_else(|| format!("INVALID_KIND:{raw}"))?,
        ),
        None => None,
    };
    let status = match v
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(
            WorkspaceItemStatus::parse_loose(Some(raw))
                .ok_or_else(|| format!("INVALID_STATUS:{raw}"))?,
        ),
        None => None,
    };
    let blocks: Vec<SurfaceBlock> = parse_opt_typed(v, "blocks")?.unwrap_or_default();
    upsert_workspace_item(
        usage_dir,
        UpsertWorkspaceInput {
            id: v.get("id").and_then(Value::as_str).map(str::to_owned),
            project_id: target.id.clone(),
            project_name: Some(target.name.clone()),
            worktree_id: v
                .get("worktree_id")
                .or_else(|| v.get("worktreeId"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| Some(target.worktree_id.clone())),
            target_page,
            slot,
            kind,
            title: v.get("title").and_then(Value::as_str).unwrap_or("").to_owned(),
            summary: v.get("summary").and_then(Value::as_str).map(str::to_owned),
            status,
            priority,
            source_agent,
            session_ref: v
                .get("session_ref")
                .or_else(|| v.get("sessionRef"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            tags: v
                .get("tags")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default(),
            pinned: v.get("pinned").and_then(Value::as_bool),
            order: v.get("order").and_then(Value::as_i64).map(|n| n as i32),
            finding: parse_opt_typed(v, "finding")?,
            plan: parse_opt_typed(v, "plan")?,
            decision: parse_opt_typed(v, "decision")?,
            consensus: parse_opt_typed(v, "consensus")?,
            todo: parse_opt_typed(v, "todo")?,
            blocks,
        },
    )
}

fn read_resource(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    uri: &str,
) -> Result<(String, String), String> {
    if uri == "helm://board/summary" {
        let projects = discover_registered_projects(usage_dir);
        let sessions = load_all_sessions(usage_dir);
        let activities = helm_agent_mesh::load_recent_activities(usage_dir);
        let payload = json!({
            "projects": projects.iter().map(|p| json!({"id": p.id, "name": p.name, "root": display_path(&p.root), "branch": p.branch})).collect::<Vec<_>>(),
            "reviewSessions": sessions,
            "recentActivities": activities.into_iter().take(20).collect::<Vec<_>>(),
        });
        return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&payload).unwrap_or_default()));
    }
    if uri == "helm://playbooks" {
        let list = list_playbooks(usage_dir, None);
        return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&list).unwrap_or_default()));
    }
    if uri == "helm://visual/apple-motion-rubric" {
        return Ok(("text/markdown".to_owned(), APPLE_MOTION_RUBRIC_MD.to_owned()));
    }
    if uri == "helm://visual/dom-audit.js" {
        return Ok(("application/javascript".to_owned(), DOM_AUDIT_PROBE_JS.to_owned()));
    }
    if uri == "helm://schema/custom-surface" {
        return Ok(("text/markdown".to_owned(), CUSTOM_SURFACE_SCHEMA_MD.to_owned()));
    }
    if uri == "helm://style/native-tokens" {
        return Ok(("text/markdown".to_owned(), NATIVE_STYLE_TOKENS_MD.to_owned()));
    }
    if let Some(rest) = uri.strip_prefix("helm://workspace/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2 && parts[1] == "state" {
            let items = if parts[0] == "all" {
                load_all_workspace_items(usage_dir)
            } else {
                load_workspace_items(usage_dir, parts[0])
            };
            let style = effective_style_profile(
                usage_dir,
                if parts[0] == "all" { None } else { Some(parts[0]) },
            );
            let payload = json!({
                "projectId": parts[0],
                "items": items,
                "style": style,
            });
            return Ok((
                "application/json".to_owned(),
                serde_json::to_string_pretty(&payload).unwrap_or_default(),
            ));
        }
    }
    if let Some(pb_id) = uri.strip_prefix("helm://playbooks/") {
        let pb = get_playbook(usage_dir, None, pb_id)
            .ok_or_else(|| format!("PLAYBOOK_NOT_FOUND:{pb_id}"))?;
        return Ok(("text/markdown".to_owned(), pb.content));
    }
    if let Some(rest) = uri.strip_prefix("helm://projects/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2 && parts[1] == "artifacts" {
            let res = execute_tool(usage_dir, scheduler, "helm_scan_stale_artifacts", &json!({ "project_id": parts[0] }))?;
            return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&res).unwrap_or_default()));
        }
        if parts.len() == 4 && parts[1] == "worktrees" {
            let pid = parts[0];
            let wt = parts[2];
            if parts[3] == "context" {
                let res = execute_tool(usage_dir, scheduler, "helm_get_project_context", &json!({ "project_id": pid, "worktree_id": wt }))?;
                return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&res).unwrap_or_default()));
            }
            if parts[3] == "ledger" {
                let runs = helm_governance::load_ledger(usage_dir, pid);
                let sessions = load_project_sessions(usage_dir, pid);
                let payload = json!({ "governanceRuns": runs, "reviewSessions": sessions });
                return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&payload).unwrap_or_default()));
            }
        }
    }
    Err(format!("RESOURCE_NOT_FOUND:{uri}"))
}

fn get_prompt(usage_dir: &Path, name: &str, args: &Value) -> Result<Value, String> {
    let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or("");
    let goal = args.get("goal").and_then(Value::as_str).unwrap_or("");
    let pb_id = match name {
        "helm-review-frontend" => "review-frontend-visual",
        "helm-review-release" => "review-release",
        "helm-review-backend" => "review-backend",
        "helm-review-fast" => "review-fast",
        "helm-vibe-cleanup" => "vibe-hygiene-cleanup",
        "helm-plan-sprint" => "review-fast",
        _ => return Err(format!("PROMPT_NOT_FOUND:{name}")),
    };
    let body = if name == "helm-plan-sprint" {
        format!(
            "请先调用 `helm_get_project_context` 与 `helm_scorecard_evaluate` 对目标「{}」做 7 维量化立项评估，输出推荐执行档位（Lite/Standard/Full）、最小允许改动目录边界与验收清单；在用户确认前暂不改代码。",
            if goal.is_empty() { "当前任务" } else { goal }
        )
    } else {
        let pb = get_playbook(usage_dir, None, pb_id)
            .map(|p| p.content)
            .unwrap_or_default();
        let cwd_note = if cwd.is_empty() { String::new() } else { format!("\n\n目标工作区：`{cwd}`") };
        let goal_note = if goal.is_empty() { String::new() } else { format!("\n关注重点：{goal}") };
        format!("{pb}{cwd_note}{goal_note}")
    };
    Ok(json!({
        "description": format!("Helm MCP Prompt: {name}"),
        "messages": [
            {
                "role": "user",
                "content": { "type": "text", "text": body }
            }
        ]
    }))
}

pub fn handle_mcp_request(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    req: &Value,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no id) require no JSON-RPC response.
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap();

    let result: Result<Value, (i32, String)> = match method {
        "initialize" => {
            let requested_version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            Ok(json!({
                "protocolVersion": requested_version,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": false, "listChanged": false },
                    "prompts": { "listChanged": false }
                },
                "serverInfo": {
                    "name": "helm",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let tool_args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match execute_tool(usage_dir, scheduler, tool_name, &tool_args) {
                Ok(data) => Ok(json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".to_owned())
                    }],
                    "isError": false
                })),
                Err(err) => Ok(json!({
                    "content": [{ "type": "text", "text": err }],
                    "isError": true
                })),
            }
        }
        "resources/list" => Ok(json!({ "resources": resource_definitions(usage_dir) })),
        "resources/templates/list" => {
            Ok(json!({ "resourceTemplates": resource_template_definitions() }))
        }
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            match read_resource(usage_dir, scheduler, uri) {
                Ok((mime, text)) => Ok(json!({
                    "contents": [{ "uri": uri, "mimeType": mime, "text": text }]
                })),
                Err(err) => Err((-32002, err)),
            }
        }
        "prompts/list" => Ok(json!({ "prompts": prompt_definitions() })),
        "prompts/get" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let pargs = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            get_prompt(usage_dir, name, &pargs).map_err(|e| (-32602, e))
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, msg)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } }),
    })
}

pub fn maybe_run_from_args() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.as_os_str() != "--mcp-server" {
        return None;
    }
    let mut explicit_dir: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        if arg == "--data-dir" {
            if let Some(p) = args.next() {
                explicit_dir = Some(PathBuf::from(p));
            }
        }
    }
    let Some(usage_dir) = explicit_dir.or_else(default_usage_dir) else {
        return Some(ExitCode::FAILURE);
    };
    let scheduler = GovernanceScheduler::default();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let Ok(raw) = line else { break };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            let err = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } });
            let _ = writeln!(out, "{err}");
            let _ = out.flush();
            continue;
        };
        if let Some(resp) = handle_mcp_request(&usage_dir, &scheduler, &req) {
            if writeln!(out, "{resp}").is_err() || out.flush().is_err() {
                break;
            }
        }
    }
    Some(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn mcp_server_handles_initialize_tools_resources_prompts_and_full_review_loop() {
        let dir = tempdir().unwrap();
        let data = dir.path().join("usage");
        let repo = dir.path().join("demo-repo");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&repo).unwrap();
        let scheduler = GovernanceScheduler::default();

        let init = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        })).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "helm");

        let tools = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/list"
        })).unwrap();
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 20);

        let resources = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 3, "method": "resources/list"
        })).unwrap();
        let res_arr = resources["result"]["resources"].as_array().unwrap();
        assert!(res_arr.len() >= 12);
        let unique_uris: std::collections::HashSet<&str> = res_arr
            .iter()
            .filter_map(|r| r.get("uri").and_then(Value::as_str))
            .collect();
        assert_eq!(unique_uris.len(), res_arr.len(), "resources/list must not contain duplicate URIs");

        let templates = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 31, "method": "resources/templates/list"
        })).unwrap();
        assert!(templates["result"]["resourceTemplates"].as_array().unwrap().len() >= 3);

        let dom_js = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 4, "method": "resources/read",
            "params": { "uri": "helm://visual/dom-audit.js" }
        })).unwrap();
        assert!(dom_js["result"]["contents"][0]["text"].as_str().unwrap().contains("docOverflowX"));

        let opened = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {
                "name": "helm_review_open_round",
                "arguments": { "cwd": repo.to_string_lossy(), "profile": "frontend", "agent": "claude" }
            }
        })).unwrap();
        let opened_json: Value = serde_json::from_str(opened["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let sid = opened_json["session"]["sessionId"].as_str().unwrap().to_owned();

        let ledger = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": {
                "name": "helm_review_submit_ledger",
                "arguments": {
                    "cwd": repo.to_string_lossy(),
                    "session_id": sid,
                    "reviewer_agent": "claude",
                    "findings": [{ "id": "F1-01", "severity": "P3", "dimension": "typography", "title": "nit", "observed": "a", "expected": "b" }],
                    "verified_scope": ["1440x900 light"]
                }
            }
        })).unwrap();
        assert_eq!(ledger["result"]["isError"], false);

        let signoff = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {
                "name": "helm_review_signoff",
                "arguments": { "cwd": repo.to_string_lossy(), "session_id": sid, "signed_by": "claude", "summary": "All visual checks green" }
            }
        })).unwrap();
        let signoff_json: Value = serde_json::from_str(signoff["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(signoff_json["signoff"]["verdict"], "go");

        // Workspace custom surface upsert, query, style propose, and cancel review
        let up = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 8, "method": "tools/call",
            "params": {
                "name": "helm_workspace_upsert",
                "arguments": {
                    "cwd": repo.to_string_lossy(),
                    "target_page": "projects.board",
                    "kind": "decision",
                    "title": "是否拆分大组件",
                    "agent": "claude",
                    "decision": {
                        "question": "是否按功能拆分？",
                        "options": [{ "id": "yes", "label": "拆分", "recommended": true }]
                    }
                }
            }
        })).unwrap();
        assert_eq!(up["result"]["isError"], false);

        let q = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 9, "method": "tools/call",
            "params": {
                "name": "helm_workspace_query",
                "arguments": { "cwd": repo.to_string_lossy(), "only_pending_human": true }
            }
        })).unwrap();
        let q_json: Value = serde_json::from_str(q["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(q_json["count"], 1);

        let cancel_target = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 10, "method": "tools/call",
            "params": {
                "name": "helm_review_open_round",
                "arguments": { "cwd": repo.to_string_lossy(), "profile": "fast", "agent": "codex" }
            }
        })).unwrap();
        let cancel_sid = serde_json::from_str::<Value>(cancel_target["result"]["content"][0]["text"].as_str().unwrap()).unwrap()["session"]["sessionId"].as_str().unwrap().to_owned();
        let cancelled = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 11, "method": "tools/call",
            "params": {
                "name": "helm_review_cancel",
                "arguments": { "session_id": cancel_sid, "reason": "用户主动取消" }
            }
        })).unwrap();
        let cancelled_json: Value = serde_json::from_str(cancelled["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cancelled_json["status"], "cancelled");

        let schema_doc = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 12, "method": "resources/read",
            "params": { "uri": "helm://schema/custom-surface" }
        })).unwrap();
        let schema_text = schema_doc["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(schema_text.contains("projects.board"));
        assert!(schema_text.contains("helm_workspace_upsert"));

        // Fail-closed security & contract checks when a registered project exists:
        // Passing an unknown project_id must NEVER fall back to project A or leak project A data.
        fs::write(
            data.join("workspace-projects.json"),
            serde_json::to_string(&json!({ "projects": [repo.to_string_lossy()] })).unwrap(),
        )
        .unwrap();
        let bad_upsert = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 13, "method": "tools/call",
            "params": {
                "name": "helm_workspace_upsert",
                "arguments": {
                    "project_id": "nonexistent-project",
                    "kind": "finding",
                    "title": "must not leak into repo A"
                }
            }
        })).unwrap();
        assert_eq!(bad_upsert["result"]["isError"], true);

        let bad_query = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 14, "method": "tools/call",
            "params": {
                "name": "helm_workspace_query",
                "arguments": { "project_id": "nonexistent-project" }
            }
        })).unwrap();
        assert_eq!(bad_query["result"]["isError"], true);

        let bad_style = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 15, "method": "tools/call",
            "params": {
                "name": "helm_style_propose",
                "arguments": {
                    "cwd": repo.to_string_lossy(),
                    "title": "bad accent",
                    "profile": { "accent": "#ff0000; background:url(javascript:alert(1))" }
                }
            }
        })).unwrap();
        assert_eq!(bad_style["result"]["isError"], true);

        let snake_style = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 16, "method": "tools/call",
            "params": {
                "name": "helm_style_propose",
                "arguments": {
                    "cwd": repo.to_string_lossy(),
                    "title": "snake case profile",
                    "profile": { "accent": "cobalt", "surface_style": "hairline", "custom_block_style": "minimal_inline" }
                }
            }
        })).unwrap();
        assert_eq!(snake_style["result"]["isError"], false);
        let snake_json: Value = serde_json::from_str(snake_style["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(snake_json["profile"]["surfaceStyle"], "hairline");
        assert_eq!(snake_json["profile"]["customBlockStyle"], "minimal_inline");
    }
}
