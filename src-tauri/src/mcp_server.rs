//! Built-in zero-dependency native Stdio MCP Server (`helm.exe --mcp-server`).
//!
//! Launches headlessly (zero WebView2, <20ms startup, ~5-10MB RSS) on demand when an external
//! Agent (Antigravity, Claude Code, Codex, OpenCode, Cursor, Gemini CLI, etc.) connects.
//! Exposes Helm's deterministic governance gates, static UI/Motion redlines, stale build
//! artifact audit/cleanup, 7-dimension scorecard, independent review-loop state machine,
//! built-in + hot-reloadable community playbooks, and non-invasive DOM audit probe.

use crate::preview_bridge::probe_loopback_http_perf;
use crate::view_resolver::build_project_handoff_bundle;
use helm_agent_mesh::{
    ack_health_signal, add_lesson, build_perf_evidence_cards, builtin_skills, cancel_session,
    delete_custom_view, delete_lesson, delete_workspace_item, effective_style_profile,
    evaluate_scorecard, get_builtin_skill, get_playbook, hot_alerts_for_context,
    inspect_agent_mcp_statuses_with_env, list_health_signals, list_playbooks, load_all_sessions,
    load_all_workspace_items, load_compare_sessions, load_custom_views, load_health_signals_store,
    load_lessons, load_perf_autopsies, load_project_sessions, load_style_config,
    load_workspace_items,
    match_lessons_for_project, mesh_data_revision_stamp, open_or_advance_round,
    promote_finding_to_lesson, propose_style_profile, query_workspace_items, record_activity,
    record_perf_autopsy, respond_workspace_decision, signoff_session, submit_ledger,
    submit_receipt, sync_observed_signals, toggle_workspace_step, update_workspace_item_status,
    upsert_compare_session, upsert_custom_view, upsert_workspace_item, AddLessonInput,
    CompareLayoutMode, CompareViewportPreset, DomAuditMetrics, FindingStatus, FixReceiptItem,
    HandoffSections, HealthSignalInput, LessonCategory, LessonScope, McpHealth, OpenReviewInput,
    PerfDomain, PerfPhase, PerfProvenance, RecordPerfAutopsyInput, ResolveEnv, ReviewFinding,
    ReviewProfile, ReviewSeverity, ScorecardInput, SignalCategory, SignalSeverity, StyleProfile,
    SubmitLedgerInput, SurfaceBlock, SurfacePageId, SurfaceSlot, UpsertCompareSessionInput,
    UpsertCustomViewInput, UpsertWorkspaceInput, ViewScope, WorkspaceItemKind,
    WorkspaceItemStatus, WorkspacePriority, WorkspaceQueryFilter, APPLE_MOTION_RUBRIC_MD,
    CUSTOM_SURFACE_SCHEMA_MD, DOM_AUDIT_PROBE_JS, NATIVE_STYLE_TOKENS_MD,
};
use helm_governance::{
    collect_worktree_changes, delete_custom_check_rule, evaluate_violations_with_approvals,
    inspect_toolchain_doctor, load_agent_check_reports, load_approvals, load_contract,
    load_custom_check_rules, load_policy_effective, load_visual_gate_policy,
    resolve_agent_check_report, run_builtin_ui_visual_audit_with_policy, save_visual_gate_policy,
    upsert_agent_check_report, upsert_custom_check_rule, AgentCheckReportInput,
    CustomCheckRuleInput, GateStatus, GateTier, GovernanceLayer, GovernanceScheduler,
    VisualGateMode, VISUAL_REDLINE_RULES,
};
use project_workspace::{
    clean_artifact_target_with_extensions_checked, delete_custom_artifact_rule, display_path,
    fast_git_summary, git_common_dir, git_common_dir_fast, group_project_candidates,
    inspect_projects_storage_with_extensions, inspect_shared_caches, load_agent_storage_findings,
    load_custom_artifact_rules, normalize_path, project_id_for_key, read_saved_roots,
    resolve_agent_storage_finding, summarize_clean_results, upsert_agent_storage_finding,
    upsert_custom_artifact_rule, worktree_id_for_path, AgentStorageFindingInput, ArtifactCategory,
    CustomArtifactRuleInput, StorageProjectInput, StorageWorktreeInput,
};
use quota_engine::readonly_snapshot::read_quota_overview_readonly;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use usage_engine::ledger_db::LedgerDb;

static LAST_HEARTBEAT_EPOCH_SECS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn quota_dir_from_usage_dir(usage_dir: &Path) -> PathBuf {
    usage_dir.parent().unwrap_or(usage_dir).join("quota")
}

fn resolve_storage_worktree_root(path: &Path, fallback_root: &Path) -> PathBuf {
    let mut cur = path;
    for _ in 0..16 {
        if cur.join(".git").exists() {
            return cur.to_path_buf();
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
    if fallback_root.is_dir() && fallback_root.join(".git").exists() {
        return fallback_root.to_path_buf();
    }
    path.to_path_buf()
}

fn head_sha_for_worktree(worktree_path: &Path) -> Option<String> {
    let out = project_workspace::run_git_safe_bounded(
        &["rev-parse", "HEAD"],
        Some(worktree_path),
        256,
        256,
    );
    if !out.ok {
        return None;
    }
    let sha = out.stdout.trim().to_owned();
    if sha.is_empty() { None } else { Some(sha) }
}

fn record_mcp_heartbeat_throttled(usage_dir: &Path, actor: &str, tool_or_event: &str) {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let prev = LAST_HEARTBEAT_EPOCH_SECS.load(Ordering::Relaxed);
    if now_secs.saturating_sub(prev) < 60 {
        return;
    }
    if LAST_HEARTBEAT_EPOCH_SECS
        .compare_exchange(prev, now_secs, Ordering::SeqCst, Ordering::Relaxed)
        .is_ok()
    {
        record_activity(
            usage_dir,
            "mcp",
            actor,
            "mcp_heartbeat",
            &format!("MCP 通道活跃（{tool_or_event}）"),
            None,
            None,
            Some("ok"),
        );
    }
}

/// Refreshes observed global health signals (quota low/errors, collector errors,
/// token spikes, and MCP path drift) into the unified `health_signals.json` bus.
pub(crate) fn refresh_observed_health_signals(usage_dir: &Path) {
    let quota_dir = quota_dir_from_usage_dir(usage_dir);
    let quota = read_quota_overview_readonly(&quota_dir);
    let mut quota_sigs = Vec::new();
    for alert in &quota.alerts {
        quota_sigs.push(HealthSignalInput {
            dedupe_key: format!("quota:{}:{}", alert.kind, alert.account_id),
            category: SignalCategory::QuotaAlert,
            severity: if alert.severity == "p0" {
                SignalSeverity::P0
            } else {
                SignalSeverity::P1
            },
            title: alert.summary.clone(),
            summary: format!(
                "账号 {} ({}) {}",
                alert.alias,
                alert.provider,
                alert
                    .error_code
                    .as_deref()
                    .map(|c| format!("返回错误码 {c}"))
                    .unwrap_or_else(|| format!("剩余 {:.1}%", alert.remaining_pct.unwrap_or(0.0)))
            ),
            source: "quota_readonly".to_owned(),
            project_id: None,
            suggested_action: Some("调用 helm_quota_alerts 查看详情，并在长任务前提醒用户切换账号或压缩上下文".to_owned()),
        });
    }
    let _ = sync_observed_signals(usage_dir, "quota:", quota_sigs);

    let sources = LedgerDb::query_sources_health_readonly(usage_dir);
    let mut col_sigs = Vec::new();
    if let Some(errs) = sources.get("errors").and_then(Value::as_array) {
        for err in errs {
            let ag = err.get("agent").and_then(Value::as_str).unwrap_or("unknown");
            let msg = err.get("error").and_then(Value::as_str).unwrap_or("采集异常");
            col_sigs.push(HealthSignalInput {
                dedupe_key: format!("collector:err:{ag}"),
                category: SignalCategory::AppFault,
                severity: SignalSeverity::P1,
                title: format!("{ag} 用量采集器报错"),
                summary: msg.to_owned(),
                source: "usage_collector".to_owned(),
                project_id: None,
                suggested_action: Some("调用 helm_usage_sources_health 检查诊断码并告知用户".to_owned()),
            });
        }
    }
    let _ = sync_observed_signals(usage_dir, "collector:", col_sigs);

    let stats = LedgerDb::query_usage_stats_readonly(usage_dir, "today");
    let mut spike_sigs = Vec::new();
    if stats.get("isTokenSpike").and_then(Value::as_bool) == Some(true) {
        let ratio = stats.get("spikeRatio24hVs7d").and_then(Value::as_f64).unwrap_or(0.0);
        spike_sigs.push(HealthSignalInput {
            dedupe_key: "usage:spike:24h".to_owned(),
            category: SignalCategory::CostSpike,
            severity: SignalSeverity::P1,
            title: format!("近 24 小时用量达 7 日均值 {ratio:.1} 倍"),
            summary: "检测到近期 Token 消耗显著异常升高，建议检查是否存在大上下文循环或重复重试。".to_owned(),
            source: "usage_stats".to_owned(),
            project_id: None,
            suggested_action: Some("调用 helm_usage_stats 与 helm_context_inspect 定位高耗会话".to_owned()),
        });
    }
    let _ = sync_observed_signals(usage_dir, "usage:", spike_sigs);

    let exe_str = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "helm.exe".to_owned());
    let mcp_env = ResolveEnv::from_system(None, exe_str);
    let statuses = inspect_agent_mcp_statuses_with_env(usage_dir, &mcp_env);
    let mut mcp_sigs = Vec::new();
    for st in statuses {
        if matches!(st.health, McpHealth::StalePath | McpHealth::ShadowConfig) {
            mcp_sigs.push(HealthSignalInput {
                dedupe_key: format!("mcp:drift:{}", st.agent),
                category: SignalCategory::AppFault,
                severity: SignalSeverity::P1,
                title: format!("{} MCP 配置路径漂移或存在影子配置", st.label),
                summary: st.health_detail.unwrap_or_else(|| "配置指向旧版路径或被重复覆盖".to_owned()),
                source: "mcp_adapters".to_owned(),
                project_id: None,
                suggested_action: Some("提醒用户在 Helm「连接管理」中一键修复配置".to_owned()),
            });
        }
    }
    let _ = sync_observed_signals(usage_dir, "mcp:", mcp_sigs);
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedProject {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) root: PathBuf,
    pub(crate) worktree_id: String,
    pub(crate) worktree_path: PathBuf,
    pub(crate) branch: Option<String>,
}

pub(crate) fn default_usage_dir() -> Option<PathBuf> {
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

pub(crate) fn discover_registered_projects(usage_dir: &Path) -> Vec<ResolvedProject> {
    let manual = read_saved_roots(&usage_dir.join("workspace-projects.json"));
    let inventory = read_saved_roots(&usage_dir.join("agent-projects.json"));
    let session_entries = usage_engine::ledger_db::LedgerDb::query_project_session_cwds_readonly(usage_dir);
    let groups = group_project_candidates(manual, inventory, session_entries);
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

pub(crate) fn resolve_target(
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
pub(crate) fn resolve_workspace_target(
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

pub(crate) fn resolve_optional_workspace_project_id(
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
            "description": "Fetch authoritative project context (slimmed by default without raw logs): contract, protected paths, governance gate summary, custom rules, live Agent check reports, lessons, context health, and top hotAlerts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "include_raw_output": { "type": "boolean", "description": "Optional: include verbose check rawOutput logs (default false to keep context compact)." }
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
            "description": "Update an existing workspace item's status, toggle a plan/todo step (`step_id` + `step_done`), or record a decision response (`chosen_option_id` / `user_note`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "id": { "type": "string" },
                    "status": { "type": "string", "enum": ["active", "pending_human", "approved", "deferred", "rejected", "resolved", "completed", "cancelled", "archived"] },
                    "step_id": { "type": "string" },
                    "step_done": { "type": "boolean" },
                    "chosen_option_id": { "type": "string" },
                    "user_note": { "type": "string" },
                    "agent": { "type": "string" }
                },
                "required": ["id"]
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
    let p1_tools = json!([
        {
            "name": "helm_view_list",
            "description": "List persistent declarative Custom Views in Helm (optionally scoped to a project).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_view_upsert",
            "description": "Create or update a persistent, refreshable declarative Custom View (`CustomViewSpec`) using whitelisted built-in read-only dataSources and native Helm Kit blocks. New agent views default to pending human confirmation.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "icon": { "type": "string" },
                    "scope": { "type": "string", "enum": ["global", "project"] },
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "agent": { "type": "string" },
                    "pinned": { "type": "boolean" },
                    "mount": { "type": "object" },
                    "refresh": { "type": "object" },
                    "dataSources": { "type": "array", "items": { "type": "object" } },
                    "data_sources": { "type": "array", "items": { "type": "object" } },
                    "blocks": { "type": "array", "items": { "type": "object" } }
                },
                "required": ["title"]
            }
        },
        {
            "name": "helm_view_delete",
            "description": "Delete a persistent Custom View by ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "helm_context_inspect",
            "description": "Inspect read-only context window occupancy, unknown-limit status (strictly null), prompt cache drop alerts, and optional single-session 5-category bloat attribution.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cwd": { "type": "string" },
                    "agent": { "type": "string" },
                    "session_key": { "type": "string" },
                    "hours": { "type": "integer" }
                }
            }
        },
        {
            "name": "helm_handoff_build",
            "description": "Build a compact, high-signal, redacted cross-Agent handoff bundle (Markdown + JSON) aggregating contract, decisions, plans/findings, live worktree diff, matching project lessons, and optional <=1500-char source session takeaway.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "session_key": { "type": "string" },
                    "target_agent": { "type": "string" },
                    "write": { "type": "boolean" },
                    "sections": { "type": "object" }
                }
            }
        },
        {
            "name": "helm_lesson_list",
            "description": "List project and global pitfalls/lessons (optionally filtered by project or category: ui | motion | backend | context | workflow).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "category": { "type": "string", "enum": ["ui", "motion", "backend", "context", "workflow"] }
                }
            }
        },
        {
            "name": "helm_lesson_add",
            "description": "Record a concise, actionable project pitfall/prevention lesson that Helm will auto-inject into future context & handoff bundles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "scope": { "type": "string", "enum": ["project", "global"] },
                    "category": { "type": "string", "enum": ["ui", "motion", "backend", "context", "workflow"] },
                    "trigger_paths": { "type": "array", "items": { "type": "string" } },
                    "symptom": { "type": "string" },
                    "rule": { "type": "string" },
                    "agent": { "type": "string" },
                    "session_key": { "type": "string" }
                },
                "required": ["symptom", "rule"]
            }
        },
        {
            "name": "helm_lesson_delete",
            "description": "Delete a project or global lesson by ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" }
                },
                "required": ["id"]
            }
        }
    ]);
    let p2_tools = json!([
        {
            "name": "helm_visual_gate_get",
            "description": "Inspect the project's Visual Redline Hard Gate policy (advisory vs blocking), available rules, and run an immediate millisecond static UI/motion/a11y redline scan on current changed frontend files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "scan": { "type": "boolean" }
                }
            }
        },
        {
            "name": "helm_visual_gate_set",
            "description": "Configure the project's Visual Redline Hard Gate mode (advisory | blocking), turn-end stop-hook enforcement, automatic lesson promotion, and per-rule overrides.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "mode": { "type": "string", "enum": ["advisory", "blocking"] },
                    "stop_hook_enabled": { "type": "boolean" },
                    "auto_record_lesson": { "type": "boolean" },
                    "disabled_rules": { "type": "array", "items": { "type": "string" } },
                    "ignore_paths": { "type": "array", "items": { "type": "string" } },
                    "agent": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_compare_session_list",
            "description": "List before/after Experience Compare Studio sessions registered for a project (or all projects).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_compare_session_upsert",
            "description": "Create or update a before/after Experience Compare Studio session with localhost/127.0.0.1 preview URLs (never remote URLs) so the user can visually compare, slow-motion inspect, and click-annotate in Helm.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "title": { "type": "string" },
                    "before_label": { "type": "string" },
                    "after_label": { "type": "string" },
                    "before_url": { "type": "string" },
                    "after_url": { "type": "string" },
                    "viewport_preset": { "type": "string", "enum": ["desktop_1440", "laptop_1280", "mobile_390", "fluid"] },
                    "layout_mode": { "type": "string", "enum": ["split", "curtain", "single"] },
                    "playback_rate": { "type": "number" },
                    "sync_scroll": { "type": "boolean" },
                    "sync_click": { "type": "boolean" },
                    "agent": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_finding_promote_lesson",
            "description": "Promote an existing visual/code Finding in the Workspace Bus directly into the Project Lessons Memory so future runs avoid repeating the same mistake.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "item_id": { "type": "string" },
                    "category": { "type": "string", "enum": ["ui", "motion", "backend", "context", "workflow"] },
                    "rule": { "type": "string" }
                },
                "required": ["item_id"]
            }
        }
    ]);
    let p3_tools = json!([
        {
            "name": "helm_perf_autopsy_list",
            "description": "List recorded frontend/backend performance autopsy runs and synthesized Before/After Anti-Bluff Evidence Cards (FPS, long tasks, CLS, p50/p95/p99, N+1 suspects, OLS memory leak slope).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_perf_autopsy_record",
            "description": "Record a frontend/backend/fullstack performance autopsy run (before or after a change) with honest metrics, steady-state memory samples, and hotspots. Helm computes OLS memory leak slope and an Anti-Bluff Evidence Card automatically.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "group_key": { "type": "string" },
                    "title": { "type": "string" },
                    "domain": { "type": "string", "enum": ["frontend", "backend", "fullstack"] },
                    "phase": { "type": "string", "enum": ["before", "after", "baseline", "spot"] },
                    "provenance": { "type": "string", "enum": ["measured", "agent_reported", "synthetic"] },
                    "url_or_command": { "type": "string" },
                    "notes": { "type": "string" },
                    "frontend": { "type": "object" },
                    "backend": { "type": "object" },
                    "memory_samples": { "type": "array", "items": { "type": "object" } },
                    "hotspots": { "type": "array", "items": { "type": "object" } },
                    "agent": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_perf_autopsy_probe",
            "description": "Run Helm's native strictly loopback-only HTTP performance probe (1 warmup + 3..30 GET samples) against a local dev/API URL to measure honest p50/p95/p99 latency & error rate, persist the run, and return the Before/After Anti-Bluff Evidence Card.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "url": { "type": "string", "description": "Loopback HTTP URL (http://127.0.0.1:<port>/... or http://localhost:<port>/...)" },
                    "runs": { "type": "integer", "minimum": 3, "maximum": 30 },
                    "phase": { "type": "string", "enum": ["before", "after", "baseline", "spot"] },
                    "group_key": { "type": "string" },
                    "title": { "type": "string" },
                    "agent": { "type": "string" }
                },
                "required": ["url"]
            }
        }
    ]);
    let v15_dual_track_and_telemetry = json!([
        {
            "name": "helm_check_rule_list",
            "description": "List custom check rules registered for a project (merged from Helm store and optional .helm/checks.json) with human trust status.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_check_rule_upsert",
            "description": "Register or update a reusable custom check rule for a project. New or modified commands always start with trusted=false until explicitly approved by the user in Helm UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "command": { "type": "string" },
                    "layer": { "type": "string", "enum": ["L1", "L2", "L3", "L4", "L5", "L6"] },
                    "tier": { "type": "string", "enum": ["quick", "pre_commit", "full"] },
                    "cwd_rel": { "type": "string" },
                    "timeout_sec": { "type": "integer", "minimum": 5, "maximum": 180 },
                    "description": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "agent": { "type": "string" }
                },
                "required": ["name", "command"]
            }
        },
        {
            "name": "helm_check_rule_delete",
            "description": "Remove a registered custom check rule from a project's Helm store.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "rule_id": { "type": "string" }
                },
                "required": ["rule_id"]
            }
        },
        {
            "name": "helm_check_report_upsert",
            "description": "Publish a live Agent code-check finding or audit result directly into Helm's main Code Checks view (merged into coverage, timeline, and check details).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "layer": { "type": "string", "enum": ["L1", "L2", "L3", "L4", "L5", "L6"] },
                    "status": { "type": "string", "enum": ["pass", "fail", "blocked"] },
                    "summary": { "type": "string" },
                    "diagnostics": { "type": "array", "items": { "type": "object" } },
                    "head_sha": { "type": "string" },
                    "suggested_action": { "type": "string" },
                    "agent": { "type": "string" }
                },
                "required": ["name", "summary"]
            }
        },
        {
            "name": "helm_check_report_resolve",
            "description": "Mark an Agent-reported code check item as resolved or reopened.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "report_id": { "type": "string" },
                    "resolved": { "type": "boolean" }
                },
                "required": ["report_id"]
            }
        },
        {
            "name": "helm_storage_rule_list",
            "description": "List custom artifact rules and Agent storage findings registered for a project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" }
                }
            }
        },
        {
            "name": "helm_storage_rule_upsert",
            "description": "Register a reusable per-project custom artifact directory rule (worktree-relative, never source or .git dirs) that fuses natively into Storage & Artifacts scans.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "id": { "type": "string" },
                    "rel_path": { "type": "string" },
                    "category": { "type": "string", "enum": ["build", "deps", "output", "cache"] },
                    "label": { "type": "string" },
                    "description": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "agent": { "type": "string" }
                },
                "required": ["rel_path", "label"]
            }
        },
        {
            "name": "helm_storage_rule_delete",
            "description": "Delete a custom artifact rule from a project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "rule_id": { "type": "string" }
                },
                "required": ["rule_id"]
            }
        },
        {
            "name": "helm_storage_finding_upsert",
            "description": "Report an Agent-discovered reclaimable artifact directory into Helm's main Storage & Artifacts cleanup table (live disk size and process locks are verified by Helm).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "worktree_id": { "type": "string" },
                    "id": { "type": "string" },
                    "rel_path": { "type": "string" },
                    "category": { "type": "string", "enum": ["build", "deps", "output", "cache"] },
                    "title": { "type": "string" },
                    "reason": { "type": "string" },
                    "risk_level": { "type": "string", "enum": ["safe", "caution", "review"] },
                    "clean_command_preview": { "type": "string" },
                    "agent": { "type": "string" }
                },
                "required": ["rel_path", "title", "reason"]
            }
        },
        {
            "name": "helm_storage_finding_resolve",
            "description": "Mark an Agent-discovered storage finding as resolved or active.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "cwd": { "type": "string" },
                    "finding_id": { "type": "string" },
                    "resolved": { "type": "boolean" }
                },
                "required": ["finding_id"]
            }
        },
        {
            "name": "helm_quota_overview",
            "description": "Read-only zero-credential overview of all connected provider quota windows, remaining percentages, reset times, credit balances, and errors.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "helm_quota_alerts",
            "description": "List active quota alerts (accounts below 20% remaining or returning provider errors) without exposing credentials.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "helm_usage_stats",
            "description": "Read-only SQLite usage & cost statistics (today | 7d | 30d | all): tokens, cache hit rate, per-agent/per-model breakdown, daily trend, and 24h-vs-7d spike detection.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "range": { "type": "string", "enum": ["today", "7d", "30d", "all"] }
                }
            }
        },
        {
            "name": "helm_usage_sources_health",
            "description": "Read-only collector health diagnostics for all local Agent usage sources (status, last scan, and CollectionDiagnostic errors).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "helm_sessions_search",
            "description": "Search local multi-agent sessions across projects by keyword, agent, project path, or minimum token threshold.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "agent": { "type": "string" },
                    "cwd": { "type": "string" },
                    "min_tokens": { "type": "number" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                }
            }
        },
        {
            "name": "helm_session_detail",
            "description": "Inspect one local session's per-model token distribution and recent 20 turns.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_key": { "type": "string" }
                },
                "required": ["session_key"]
            }
        },
        {
            "name": "helm_app_health",
            "description": "Inspect Helm's own live runtime health: version, quota alerts, usage collector faults, MCP adapter drift, and active hot health signals.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "helm_signals_list",
            "description": "List unified hot-driven health signals (frontend uncaught errors, collector failures, quota alerts, token spikes, governance/storage alerts).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "include_resolved": { "type": "boolean" }
                }
            }
        },
        {
            "name": "helm_signals_ack",
            "description": "Acknowledge or resolve a hot health signal after notifying the user or verifying recovery.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "signal_id": { "type": "string" },
                    "acked": { "type": "boolean" },
                    "resolved": { "type": "boolean" }
                },
                "required": ["signal_id"]
            }
        }
    ]);
    if let Some(a) = tools.as_array_mut() {
        if let Some(b) = extra.as_array() {
            a.extend(b.iter().cloned());
        }
        if let Some(c) = p1_tools.as_array() {
            a.extend(c.iter().cloned());
        }
        if let Some(d) = p2_tools.as_array() {
            a.extend(d.iter().cloned());
        }
        if let Some(e) = p3_tools.as_array() {
            a.extend(e.iter().cloned());
        }
        if let Some(f) = v15_dual_track_and_telemetry.as_array() {
            a.extend(f.iter().cloned());
        }
    }
    tools
}

fn resource_definitions(usage_dir: &Path) -> Value {
    let mut resources = vec![
        json!({
            "uri": "helm://health/live",
            "name": "Helm Live Self-Diagnostics & Health",
            "description": "Live aggregated Helm health snapshot: active signals, quota alerts, collector errors, and MCP drift.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "helm://signals/inbox",
            "name": "Helm Hot Health Signals Inbox",
            "description": "Subscribable hot-driven signal queue pushed to connected Agents whenever Helm or project health degrades.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "helm://quota/summary",
            "name": "Helm Read-Only Quota Overview",
            "description": "Credential-free snapshot of connected provider quota windows, remaining percentages, balances, and alerts.",
            "mimeType": "application/json"
        }),
        json!({
            "uri": "helm://usage/summary",
            "name": "Helm Usage & Cost Statistics Summary",
            "description": "Read-only 24h/7d/30d token usage, cache hit rate, per-agent/model breakdown, and spike detection.",
            "mimeType": "application/json"
        }),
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
        json!({
            "uri": "helm://skills",
            "name": "Helm Official Agent Skills Index",
            "description": "Index of built-in `helm-*` Agent skills (`helm-workspace`, `helm-view-builder`, `helm-handoff`, `helm-alchemy`).",
            "mimeType": "application/json"
        }),
    ];
    let mut seen_uris: std::collections::HashSet<String> = resources
        .iter()
        .filter_map(|r| r.get("uri").and_then(Value::as_str).map(str::to_owned))
        .collect();
    for sk in builtin_skills() {
        if seen_uris.insert(sk.mcp_uri.clone()) {
            resources.push(json!({
                "uri": sk.mcp_uri,
                "name": sk.title,
                "description": sk.summary,
                "mimeType": "text/markdown"
            }));
        }
    }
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
            "uriTemplate": "helm://skills/{skill_id}",
            "name": "Helm Official Skill Markdown",
            "description": "Built-in `helm-*` skill guide (`helm-workspace`, `helm-view-builder`, `helm-handoff`, `helm-alchemy`).",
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

pub(crate) fn execute_tool(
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
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_list_projects");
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
            let hot_alerts = hot_alerts_for_context(usage_dir, None, 3);
            Ok(json!({ "projects": items, "total": items.len(), "hotAlerts": hot_alerts }))
        }
        "helm_get_project_context" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_get_project_context");
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let include_raw_output = args
                .get("include_raw_output")
                .or_else(|| args.get("includeRawOutput"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut state = scheduler.inspect_state(
                usage_dir,
                &target.id,
                &target.worktree_id,
                &target.worktree_path,
            );
            if !include_raw_output {
                if let Some(ref mut latest) = state.latest_run {
                    for chk in &mut latest.checks {
                        chk.raw_output = None;
                        if chk.diagnostics.len() > 8 {
                            chk.diagnostics.truncate(8);
                        }
                    }
                    if latest.fix_prompt.len() > 2400 {
                        latest.fix_prompt = latest.fix_prompt.chars().take(2400).collect();
                    }
                }
            }
            let sessions = load_project_sessions(usage_dir, &target.id);
            let review_md_excerpt = state
                .doctor
                .docs
                .review_md_path
                .as_deref()
                .and_then(|rel| fs::read_to_string(target.worktree_path.join(rel)).ok())
                .map(|s| s.chars().take(2400).collect::<String>());
            let dirty_paths: Vec<String> = collect_worktree_changes(&target.worktree_path, None)
                .changed_files
                .into_iter()
                .map(|(p, _)| p)
                .collect();
            let lessons = match_lessons_for_project(usage_dir, Some(&target.id), &dirty_paths, 8);
            let ctx_health = usage_engine::context_health::inspect_context_health(
                usage_dir,
                &usage_engine::context_health::ContextHealthFilter {
                    cwd_prefix: Some(display_path(&target.worktree_path)),
                    hours: Some(24),
                    limit: Some(5),
                    ..Default::default()
                },
            );
            let hot_alerts = hot_alerts_for_context(usage_dir, Some(&target.id), 3);
            Ok(json!({
                "hotAlerts": hot_alerts,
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
                "visualGatePolicy": load_visual_gate_policy(usage_dir, &target.id),
                "liveViolations": state.live_violations,
                "circuitBreaker": state.circuit_breaker,
                "latestRun": state.latest_run,
                "customCheckRules": state.custom_rules,
                "agentCheckReports": state.agent_reports,
                "reviewMdExcerpt": review_md_excerpt,
                "lessons": lessons,
                "contextHealth": ctx_health,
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
                .map(|p| {
                    let wt_root = resolve_storage_worktree_root(&p.worktree_path, &p.root);
                    let wt_id = worktree_id_for_path(&p.id, &wt_root);
                    StorageProjectInput {
                        project_id: p.id.clone(),
                        project_name: p.name.clone(),
                        is_git: git_common_dir(&wt_root).is_some(),
                        worktrees: vec![StorageWorktreeInput {
                            id: wt_id,
                            name: p.name.clone(),
                            path: wt_root,
                            branch: p.branch.clone(),
                            is_main: true,
                        }],
                    }
                })
                .collect();
            let scan = inspect_projects_storage_with_extensions(
                usage_dir,
                &inputs,
                scope,
                inspect_shared_caches(),
            );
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
                .map(|p| {
                    let wt_root = resolve_storage_worktree_root(&p.worktree_path, &p.root);
                    let wt_id = worktree_id_for_path(&p.id, &wt_root);
                    StorageProjectInput {
                        project_id: p.id.clone(),
                        project_name: p.name.clone(),
                        is_git: git_common_dir(&wt_root).is_some(),
                        worktrees: vec![StorageWorktreeInput {
                            id: wt_id,
                            name: p.name.clone(),
                            path: wt_root,
                            branch: p.branch.clone(),
                            is_main: true,
                        }],
                    }
                })
                .collect();
            let scan = inspect_projects_storage_with_extensions(
                usage_dir,
                &inputs,
                scope,
                inspect_shared_caches(),
            );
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
                let wt_root = resolve_storage_worktree_root(wt, wt);
                let is_git = git_common_dir(&wt_root).is_some();
                // Security invariant: MCP dry_run=false NEVER auto-deletes unapproved Agent custom rules
                // or Agent storage findings; those require explicit 2-step confirmation in Helm desktop UI.
                results.push(clean_artifact_target_with_extensions_checked(
                    usage_dir,
                    &art.project_id,
                    &art.worktree_id,
                    &wt_root,
                    &art.rel_path,
                    is_git,
                    false,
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
            let step_id = args
                .get("step_id")
                .or_else(|| args.get("stepId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let chosen_option = args
                .get("chosen_option_id")
                .or_else(|| args.get("chosenOptionId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let user_note = args
                .get("user_note")
                .or_else(|| args.get("userNote"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let parsed_status =
                WorkspaceItemStatus::parse_loose(args.get("status").and_then(Value::as_str));

            let item = if let Some(sid) = step_id {
                let done = args
                    .get("step_done")
                    .or_else(|| args.get("stepDone"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                toggle_workspace_step(usage_dir, &target.id, id, sid, done)?
            } else if chosen_option.is_some() || user_note.is_some() {
                let st = parsed_status.unwrap_or(WorkspaceItemStatus::Approved);
                respond_workspace_decision(
                    usage_dir,
                    &target.id,
                    id,
                    st,
                    chosen_option.map(str::to_owned),
                    user_note.map(str::to_owned),
                )?
            } else {
                let status = parsed_status.ok_or_else(|| "INVALID_STATUS".to_owned())?;
                update_workspace_item_status(usage_dir, &target.id, id, status, actor)?
            };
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
        "helm_view_list" => {
            let pid =
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?;
            let views = load_custom_views(usage_dir, pid.as_deref());
            Ok(json!({
                "count": views.len(),
                "views": views
            }))
        }
        "helm_view_upsert" => {
            let mut normalized = args.clone();
            if let Some(obj) = normalized.as_object_mut() {
                if !obj.contains_key("sourceAgent") && !obj.contains_key("source_agent") {
                    obj.insert("sourceAgent".to_owned(), json!(actor));
                }
                if obj.get("scope").and_then(Value::as_str) != Some("global") {
                    if let Ok(Some(pid)) = resolve_optional_workspace_project_id(
                        usage_dir,
                        project_id,
                        cwd,
                        worktree_id,
                    ) {
                        obj.remove("project_id");
                        obj.insert("projectId".to_owned(), json!(pid));
                        if !obj.contains_key("scope") {
                            obj.insert("scope".to_owned(), json!(ViewScope::Project));
                        }
                    }
                } else {
                    obj.remove("project_id");
                    obj.remove("projectId");
                }
            }
            let input: UpsertCustomViewInput = serde_json::from_value(normalized)
                .map_err(|e| format!("INVALID_VIEW_SPEC:{e}"))?;
            let saved = upsert_custom_view(usage_dir, input)?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "view_upsert",
                &format!("创建/更新自定义工作面「{}」({})", saved.title, saved.id),
                saved.project_id.as_deref(),
                None,
                Some("ok"),
            );
            Ok(serde_json::to_value(saved).unwrap_or_else(|_| json!({})))
        }
        "helm_view_delete" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "VIEW_ID_REQUIRED".to_owned())?;
            let removed = delete_custom_view(usage_dir, id)?;
            Ok(json!({ "id": id, "removed": removed }))
        }
        "helm_context_inspect" => {
            let session_key = args
                .get("session_key")
                .or_else(|| args.get("sessionKey"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let filter = usage_engine::context_health::ContextHealthFilter {
                cwd_prefix: cwd.map(str::to_owned),
                agent: args.get("agent").and_then(Value::as_str).map(str::to_owned),
                session_key: session_key.map(str::to_owned),
                hours: args.get("hours").and_then(Value::as_u64),
                limit: args.get("limit").and_then(Value::as_u64).map(|n| n as usize),
            };
            let summary = usage_engine::context_health::inspect_context_health(usage_dir, &filter);
            let bloat = session_key.and_then(|sk| {
                usage_engine::context_health::inspect_session_bloat(usage_dir, sk, None).ok()
            });
            Ok(json!({
                "summary": summary,
                "bloat": bloat
            }))
        }
        "helm_handoff_build" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let session_key = args
                .get("session_key")
                .or_else(|| args.get("sessionKey"))
                .and_then(Value::as_str);
            let target_agent = args
                .get("target_agent")
                .or_else(|| args.get("targetAgent"))
                .and_then(Value::as_str);
            let write_file = args.get("write").and_then(Value::as_bool).unwrap_or(false);
            let sections: Option<HandoffSections> = args
                .get("sections")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let bundle = build_project_handoff_bundle(
                usage_dir,
                &target.id,
                &target.name,
                &target.worktree_id,
                &target.worktree_path,
                session_key,
                target_agent,
                sections,
                write_file,
                None,
            )?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "handoff_build",
                &format!("生成无损交接包（{}，约 {} 字）", target.name, bundle.char_count),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(serde_json::to_value(bundle).unwrap_or_else(|_| json!({})))
        }
        "helm_lesson_list" => {
            let pid =
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?;
            let cat = args
                .get("category")
                .and_then(Value::as_str)
                .map(LessonCategory::parse_loose);
            let list = load_lessons(usage_dir, pid.as_deref(), cat);
            Ok(json!({ "count": list.len(), "lessons": list }))
        }
        "helm_lesson_add" => {
            let scope = args
                .get("scope")
                .and_then(Value::as_str)
                .map(LessonScope::parse_loose);
            let pid = if scope == Some(LessonScope::Global) {
                None
            } else {
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?
            };
            let trigger_paths: Vec<String> = args
                .get("trigger_paths")
                .or_else(|| args.get("triggerPaths"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let entry = add_lesson(
                usage_dir,
                AddLessonInput {
                    id: args.get("id").and_then(Value::as_str).map(str::to_owned),
                    scope,
                    project_id: pid,
                    category: args
                        .get("category")
                        .and_then(Value::as_str)
                        .map(LessonCategory::parse_loose),
                    trigger_paths,
                    symptom: args
                        .get("symptom")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    rule: args
                        .get("rule")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    source_agent: Some(actor.to_owned()),
                    source_session: args
                        .get("session_key")
                        .or_else(|| args.get("sourceSession"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                },
            )?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "lesson_add",
                &format!("记录项目错题 [{}] {}", entry.category.label(), entry.rule),
                entry.project_id.as_deref(),
                None,
                Some("ok"),
            );
            Ok(serde_json::to_value(entry).unwrap_or_else(|_| json!({})))
        }
        "helm_lesson_delete" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "LESSON_ID_REQUIRED".to_owned())?;
            let removed = delete_lesson(usage_dir, id)?;
            Ok(json!({ "id": id, "removed": removed }))
        }
        "helm_visual_gate_get" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let policy = load_visual_gate_policy(usage_dir, &target.id);
            let do_scan = args.get("scan").and_then(Value::as_bool).unwrap_or(true);
            let scan_result = if do_scan && target.worktree_path.is_dir() {
                let changes = collect_worktree_changes(&target.worktree_path, None);
                Some(run_builtin_ui_visual_audit_with_policy(
                    &target.worktree_path,
                    &changes,
                    &policy,
                ))
            } else {
                None
            };
            Ok(json!({
                "projectId": target.id,
                "policy": policy,
                "rules": VISUAL_REDLINE_RULES,
                "scan": scan_result
            }))
        }
        "helm_visual_gate_set" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let mut policy = load_visual_gate_policy(usage_dir, &target.id);
            if let Some(m) = args
                .get("mode")
                .and_then(Value::as_str)
                .and_then(|s| VisualGateMode::parse_loose(Some(s)))
            {
                policy.mode = m;
            }
            if let Some(v) = args
                .get("stop_hook_enabled")
                .or_else(|| args.get("stopHookEnabled"))
                .and_then(Value::as_bool)
            {
                policy.stop_hook_enabled = v;
            }
            if let Some(v) = args
                .get("auto_record_lesson")
                .or_else(|| args.get("autoRecordLesson"))
                .and_then(Value::as_bool)
            {
                policy.auto_record_lesson = v;
            }
            if let Some(arr) = args
                .get("disabled_rules")
                .or_else(|| args.get("disabledRules"))
                .and_then(Value::as_array)
            {
                policy.disabled_rules = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
            }
            if let Some(arr) = args
                .get("ignore_paths")
                .or_else(|| args.get("ignorePaths"))
                .and_then(Value::as_array)
            {
                policy.ignore_paths = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
            }
            let saved = save_visual_gate_policy(usage_dir, &target.id, policy)?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "visual_gate_set",
                &format!("更新视觉红线门禁策略：{}", saved.mode.as_str()),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(json!({ "projectId": target.id, "policy": saved }))
        }
        "helm_compare_session_list" => {
            let pid =
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?;
            let sessions = load_compare_sessions(usage_dir, pid.as_deref());
            Ok(json!({ "count": sessions.len(), "sessions": sessions }))
        }
        "helm_compare_session_upsert" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let viewport_preset = args
                .get("viewport_preset")
                .or_else(|| args.get("viewportPreset"))
                .and_then(Value::as_str)
                .and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                    "desktop1440" | "desktop_1440" | "1440" => Some(CompareViewportPreset::Desktop1440),
                    "laptop1280" | "laptop_1280" | "1280" => Some(CompareViewportPreset::Laptop1280),
                    "mobile390" | "mobile_390" | "390" => Some(CompareViewportPreset::Mobile390),
                    "fluid" => Some(CompareViewportPreset::Fluid),
                    _ => None,
                });
            let layout_mode = args
                .get("layout_mode")
                .or_else(|| args.get("layoutMode"))
                .and_then(Value::as_str)
                .and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                    "split" => Some(CompareLayoutMode::Split),
                    "curtain" => Some(CompareLayoutMode::Curtain),
                    "single" => Some(CompareLayoutMode::Single),
                    _ => None,
                });
            let sess = upsert_compare_session(
                usage_dir,
                UpsertCompareSessionInput {
                    id: args.get("id").and_then(Value::as_str).map(str::to_owned),
                    project_id: target.id.clone(),
                    title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                    before_label: args
                        .get("before_label")
                        .or_else(|| args.get("beforeLabel"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    after_label: args
                        .get("after_label")
                        .or_else(|| args.get("afterLabel"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    before_url: args
                        .get("before_url")
                        .or_else(|| args.get("beforeUrl"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    after_url: args
                        .get("after_url")
                        .or_else(|| args.get("afterUrl"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    viewport_preset,
                    layout_mode,
                    playback_rate: args
                        .get("playback_rate")
                        .or_else(|| args.get("playbackRate"))
                        .and_then(Value::as_f64),
                    sync_scroll: args
                        .get("sync_scroll")
                        .or_else(|| args.get("syncScroll"))
                        .and_then(Value::as_bool),
                    sync_click: args
                        .get("sync_click")
                        .or_else(|| args.get("syncClick"))
                        .and_then(Value::as_bool),
                    source_agent: Some(actor.to_owned()),
                },
            )?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "compare_session_upsert",
                &format!("推送体验对比会话「{}」", sess.title),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(serde_json::to_value(sess).unwrap_or_else(|_| json!({})))
        }
        "helm_finding_promote_lesson" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let item_id = args
                .get("item_id")
                .or_else(|| args.get("itemId"))
                .and_then(Value::as_str)
                .ok_or_else(|| "ITEM_ID_REQUIRED".to_owned())?;
            let cat = args
                .get("category")
                .and_then(Value::as_str)
                .map(LessonCategory::parse_loose);
            let rule = args.get("rule").and_then(Value::as_str);
            let (finding, lesson) =
                promote_finding_to_lesson(usage_dir, &target.id, item_id, cat, rule)?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "finding_promote_lesson",
                &format!("将驳回发现沉淀入项目错题本：{}", lesson.rule),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(json!({ "finding": finding, "lesson": lesson }))
        }
        "helm_perf_autopsy_list" => {
            let pid =
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?;
            let runs = load_perf_autopsies(usage_dir, pid.as_deref());
            let cards = build_perf_evidence_cards(&runs);
            Ok(json!({
                "count": runs.len(),
                "runs": runs,
                "evidenceCards": cards
            }))
        }
        "helm_perf_autopsy_record" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let mut normalized = args.clone();
            if let Some(obj) = normalized.as_object_mut() {
                obj.remove("project_id");
                obj.insert("projectId".to_owned(), json!(target.id));
                if !obj.contains_key("sourceAgent") && !obj.contains_key("source_agent") {
                    obj.insert("sourceAgent".to_owned(), json!(actor));
                }
                if !obj.contains_key("provenance") {
                    obj.insert("provenance".to_owned(), json!(PerfProvenance::AgentReported));
                }
            }
            let input: RecordPerfAutopsyInput = serde_json::from_value(normalized)
                .map_err(|e| format!("INVALID_PERF_AUTOPSY:{e}"))?;
            let run = record_perf_autopsy(usage_dir, input)?;
            let all_runs = load_perf_autopsies(usage_dir, Some(&target.id));
            let card = build_perf_evidence_cards(&all_runs)
                .into_iter()
                .find(|c| c.group_key == run.group_key);
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "perf_autopsy_record",
                &format!("记录性能验尸样本「{}」({:?})", run.title, run.phase),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(json!({ "run": run, "evidenceCard": card }))
        }
        "helm_perf_autopsy_probe" => {
            let target = resolve_workspace_target(usage_dir, project_id, cwd, worktree_id)?;
            let url = args
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| "PERF_PROBE_URL_REQUIRED".to_owned())?;
            let runs = args
                .get("runs")
                .and_then(Value::as_u64)
                .unwrap_or(10) as u32;
            let phase = args
                .get("phase")
                .and_then(Value::as_str)
                .and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                    "before" => Some(PerfPhase::Before),
                    "after" => Some(PerfPhase::After),
                    "baseline" => Some(PerfPhase::Baseline),
                    "spot" => Some(PerfPhase::Spot),
                    _ => None,
                })
                .unwrap_or(PerfPhase::After);
            let (backend_metrics, hotspots) = probe_loopback_http_perf(url, runs)?;
            let run = record_perf_autopsy(
                usage_dir,
                RecordPerfAutopsyInput {
                    project_id: target.id.clone(),
                    group_key: args
                        .get("group_key")
                        .or_else(|| args.get("groupKey"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    title: args
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| Some(format!("本地接口压测 · {url}"))),
                    domain: Some(PerfDomain::Backend),
                    phase: Some(phase),
                    provenance: Some(PerfProvenance::Measured),
                    source_agent: Some(actor.to_owned()),
                    url_or_command: Some(url.to_owned()),
                    backend: Some(backend_metrics),
                    hotspots,
                    ..Default::default()
                },
            )?;
            let all_runs = load_perf_autopsies(usage_dir, Some(&target.id));
            let card = build_perf_evidence_cards(&all_runs)
                .into_iter()
                .find(|c| c.group_key == run.group_key);
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "perf_autopsy_probe",
                &format!("完成本地环回接口性能实测：{}", run.title),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(json!({ "run": run, "evidenceCard": card }))
        }
        "helm_check_rule_list" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_check_rule_list");
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let rules = load_custom_check_rules(usage_dir, &target.id, &target.worktree_path);
            let sha = head_sha_for_worktree(&target.worktree_path);
            let reports = load_agent_check_reports(
                usage_dir,
                &target.id,
                Some(&target.worktree_id),
                sha.as_deref(),
            );
            Ok(json!({ "projectId": target.id, "rules": rules, "agentReports": reports }))
        }
        "helm_check_rule_upsert" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let layer = args
                .get("layer")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_value::<GovernanceLayer>(json!(s)).ok());
            let tier = match args.get("tier").and_then(Value::as_str) {
                Some("quick") => Some(GateTier::Quick),
                Some("full") => Some(GateTier::Full),
                Some("pre_commit") | Some("pre-commit") => Some(GateTier::PreCommit),
                _ => None,
            };
            let rule = upsert_custom_check_rule(
                usage_dir,
                &target.id,
                CustomCheckRuleInput {
                    id: args.get("id").and_then(Value::as_str).map(str::to_owned),
                    name: args.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
                    layer,
                    tier,
                    command: args.get("command").and_then(Value::as_str).unwrap_or("").to_owned(),
                    cwd_rel: args.get("cwd_rel").or_else(|| args.get("cwdRel")).and_then(Value::as_str).map(str::to_owned),
                    timeout_sec: args.get("timeout_sec").or_else(|| args.get("timeoutSec")).and_then(Value::as_u64),
                    description: args.get("description").and_then(Value::as_str).map(str::to_owned),
                    registered_by: Some(actor.to_owned()),
                    enabled: args.get("enabled").and_then(Value::as_bool),
                },
            )?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "check_rule_upsert",
                &format!("提议新增自定义检查规则：{}", rule.name),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(json!({
                "rule": rule,
                "requiresHumanTrust": !rule.trusted,
                "note": "规则已写入并显示在 Helm「代码检查」页，需用户在界面点击批准信任后才会自动执行。"
            }))
        }
        "helm_check_rule_delete" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let rule_id = args.get("rule_id").or_else(|| args.get("ruleId")).and_then(Value::as_str).unwrap_or("");
            let removed = delete_custom_check_rule(usage_dir, &target.id, rule_id)?;
            Ok(json!({ "removed": removed, "ruleId": rule_id }))
        }
        "helm_check_report_upsert" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let layer = args
                .get("layer")
                .and_then(Value::as_str)
                .and_then(|s| serde_json::from_value::<GovernanceLayer>(json!(s)).ok());
            let status = match args.get("status").and_then(Value::as_str) {
                Some("pass") => Some(GateStatus::Pass),
                Some("blocked") => Some(GateStatus::Blocked),
                _ => Some(GateStatus::Fail),
            };
            let diagnostics = parse_opt_typed(args, "diagnostics")?.unwrap_or_default();
            let report = upsert_agent_check_report(
                usage_dir,
                &target.id,
                AgentCheckReportInput {
                    id: args.get("id").and_then(Value::as_str).map(str::to_owned),
                    worktree_id: Some(target.worktree_id.clone()),
                    name: args.get("name").and_then(Value::as_str).unwrap_or("").to_owned(),
                    layer,
                    status,
                    summary: args.get("summary").and_then(Value::as_str).unwrap_or("").to_owned(),
                    diagnostics,
                    source_agent: Some(actor.to_owned()),
                    head_sha: args.get("head_sha").or_else(|| args.get("headSha")).and_then(Value::as_str).map(str::to_owned),
                    suggested_action: args.get("suggested_action").or_else(|| args.get("suggestedAction")).and_then(Value::as_str).map(str::to_owned),
                },
            )?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "check_report_upsert",
                &format!("上报代码检查发现：{}", report.name),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(json!({ "report": report }))
        }
        "helm_check_report_resolve" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let report_id = args.get("report_id").or_else(|| args.get("reportId")).and_then(Value::as_str).unwrap_or("");
            let resolved = args.get("resolved").and_then(Value::as_bool).unwrap_or(true);
            let updated = resolve_agent_check_report(usage_dir, &target.id, report_id, resolved)?;
            Ok(json!({ "updated": updated }))
        }
        "helm_storage_rule_list" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_storage_rule_list");
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let rules = load_custom_artifact_rules(usage_dir, &target.id);
            let findings = load_agent_storage_findings(usage_dir, &target.id);
            Ok(json!({ "projectId": target.id, "rules": rules, "findings": findings }))
        }
        "helm_storage_rule_upsert" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let category = match args.get("category").and_then(Value::as_str) {
                Some("build") => Some(ArtifactCategory::Build),
                Some("deps") => Some(ArtifactCategory::Deps),
                Some("output") => Some(ArtifactCategory::Output),
                Some("cache") => Some(ArtifactCategory::Cache),
                _ => None,
            };
            let rule = upsert_custom_artifact_rule(
                usage_dir,
                &target.id,
                CustomArtifactRuleInput {
                    id: args.get("id").and_then(Value::as_str).map(str::to_owned),
                    rel_path: args.get("rel_path").or_else(|| args.get("relPath")).and_then(Value::as_str).unwrap_or("").to_owned(),
                    category,
                    label: args.get("label").and_then(Value::as_str).unwrap_or("").to_owned(),
                    description: args.get("description").and_then(Value::as_str).map(str::to_owned),
                    registered_by: Some(actor.to_owned()),
                    enabled: args.get("enabled").and_then(Value::as_bool),
                },
            )?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "storage_rule_upsert",
                &format!("注册自定义产物规则：{} ({})", rule.label, rule.rel_path),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(json!({ "rule": rule }))
        }
        "helm_storage_rule_delete" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let rule_id = args.get("rule_id").or_else(|| args.get("ruleId")).and_then(Value::as_str).unwrap_or("");
            let removed = delete_custom_artifact_rule(usage_dir, &target.id, rule_id)?;
            Ok(json!({ "removed": removed, "ruleId": rule_id }))
        }
        "helm_storage_finding_upsert" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let wt_root = resolve_storage_worktree_root(&target.worktree_path, &target.root);
            let canonical_wt_id = worktree_id_for_path(&target.id, &wt_root);
            let category = match args.get("category").and_then(Value::as_str) {
                Some("build") => Some(ArtifactCategory::Build),
                Some("deps") => Some(ArtifactCategory::Deps),
                Some("output") => Some(ArtifactCategory::Output),
                Some("cache") => Some(ArtifactCategory::Cache),
                _ => None,
            };
            let finding = upsert_agent_storage_finding(
                usage_dir,
                &target.id,
                AgentStorageFindingInput {
                    id: args.get("id").and_then(Value::as_str).map(str::to_owned),
                    worktree_id: Some(canonical_wt_id),
                    rel_path: args.get("rel_path").or_else(|| args.get("relPath")).and_then(Value::as_str).unwrap_or("").to_owned(),
                    category,
                    title: args.get("title").and_then(Value::as_str).unwrap_or("").to_owned(),
                    reason: args.get("reason").and_then(Value::as_str).unwrap_or("").to_owned(),
                    risk_level: args.get("risk_level").or_else(|| args.get("riskLevel")).and_then(Value::as_str).map(str::to_owned),
                    clean_command_preview: args.get("clean_command_preview").or_else(|| args.get("cleanCommandPreview")).and_then(Value::as_str).map(str::to_owned),
                    source_agent: Some(actor.to_owned()),
                },
            )?;
            record_activity(
                usage_dir,
                "mcp",
                actor,
                "storage_finding_upsert",
                &format!("上报空间产物发现：{} ({})", finding.title, finding.rel_path),
                Some(&target.id),
                None,
                Some("ok"),
            );
            Ok(json!({ "finding": finding }))
        }
        "helm_storage_finding_resolve" => {
            let target = resolve_target(usage_dir, project_id, cwd, worktree_id)?;
            let finding_id = args.get("finding_id").or_else(|| args.get("findingId")).and_then(Value::as_str).unwrap_or("");
            let resolved = args.get("resolved").and_then(Value::as_bool).unwrap_or(true);
            let updated = resolve_agent_storage_finding(usage_dir, &target.id, finding_id, resolved)?;
            Ok(json!({ "updated": updated }))
        }
        "helm_quota_overview" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_quota_overview");
            let overview = read_quota_overview_readonly(&quota_dir_from_usage_dir(usage_dir));
            Ok(serde_json::to_value(overview).unwrap_or_else(|_| json!({})))
        }
        "helm_quota_alerts" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_quota_alerts");
            let overview = read_quota_overview_readonly(&quota_dir_from_usage_dir(usage_dir));
            Ok(json!({
                "available": overview.available,
                "lowestRemainingPct": overview.lowest_remaining_pct,
                "errorCount": overview.error_count,
                "lowQuotaCount": overview.low_quota_count,
                "alerts": overview.alerts
            }))
        }
        "helm_usage_stats" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_usage_stats");
            let range = args.get("range").and_then(Value::as_str).unwrap_or("7d");
            Ok(LedgerDb::query_usage_stats_readonly(usage_dir, range))
        }
        "helm_usage_sources_health" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_usage_sources_health");
            Ok(LedgerDb::query_sources_health_readonly(usage_dir))
        }
        "helm_sessions_search" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_sessions_search");
            let q = args.get("query").and_then(Value::as_str);
            let ag = args.get("agent").and_then(Value::as_str);
            let cwd_f = args.get("cwd").and_then(Value::as_str);
            let min_tok = args.get("min_tokens").or_else(|| args.get("minTokens")).and_then(Value::as_f64);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
            Ok(LedgerDb::search_sessions_readonly(usage_dir, q, ag, cwd_f, min_tok, limit))
        }
        "helm_session_detail" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_session_detail");
            let key = args
                .get("session_key")
                .or_else(|| args.get("sessionKey"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if key.trim().is_empty() {
                return Err("SESSION_KEY_REQUIRED".to_owned());
            }
            Ok(LedgerDb::get_session_detail_readonly(usage_dir, key))
        }
        "helm_app_health" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_app_health");
            refresh_observed_health_signals(usage_dir);
            let quota = read_quota_overview_readonly(&quota_dir_from_usage_dir(usage_dir));
            let sources = LedgerDb::query_sources_health_readonly(usage_dir);
            let (revision, signals) = list_health_signals(usage_dir, false, None);
            let unread = signals.iter().filter(|s| !s.acked).count();
            Ok(json!({
                "version": env!("CARGO_PKG_VERSION"),
                "signalRevision": revision,
                "unreadSignalCount": unread,
                "activeSignalCount": signals.len(),
                "signals": signals,
                "quotaSummary": {
                    "available": quota.available,
                    "accountCount": quota.account_count,
                    "errorCount": quota.error_count,
                    "lowQuotaCount": quota.low_quota_count,
                    "lowestRemainingPct": quota.lowest_remaining_pct
                },
                "usageSources": {
                    "available": sources.get("available"),
                    "sourceCount": sources.get("sourceCount"),
                    "errorCount": sources.get("errorCount"),
                    "errors": sources.get("errors")
                }
            }))
        }
        "helm_signals_list" => {
            record_mcp_heartbeat_throttled(usage_dir, actor, "helm_signals_list");
            refresh_observed_health_signals(usage_dir);
            let resolved_pid =
                resolve_optional_workspace_project_id(usage_dir, project_id, cwd, worktree_id)?;
            let include_resolved = args
                .get("include_resolved")
                .or_else(|| args.get("includeResolved"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (revision, signals) =
                list_health_signals(usage_dir, include_resolved, resolved_pid.as_deref());
            let unread = signals.iter().filter(|s| !s.resolved && !s.acked).count();
            Ok(json!({
                "revision": revision,
                "unreadCount": unread,
                "count": signals.len(),
                "signals": signals
            }))
        }
        "helm_signals_ack" => {
            let sig_id = args
                .get("signal_id")
                .or_else(|| args.get("signalId"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if sig_id.trim().is_empty() {
                return Err("SIGNAL_ID_REQUIRED".to_owned());
            }
            let acked = args.get("acked").and_then(Value::as_bool).or(Some(true));
            let resolved = args.get("resolved").and_then(Value::as_bool);
            let updated = ack_health_signal(usage_dir, sig_id, acked, resolved)?;
            Ok(json!({ "updated": updated }))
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
    if uri == "helm://health/live" {
        let val = execute_tool(usage_dir, scheduler, "helm_app_health", &json!({}))?;
        return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&val).unwrap_or_default()));
    }
    if uri == "helm://signals/inbox" {
        let val = execute_tool(usage_dir, scheduler, "helm_signals_list", &json!({ "include_resolved": false }))?;
        return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&val).unwrap_or_default()));
    }
    if uri == "helm://quota/summary" {
        let val = execute_tool(usage_dir, scheduler, "helm_quota_overview", &json!({}))?;
        return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&val).unwrap_or_default()));
    }
    if uri == "helm://usage/summary" {
        let val = execute_tool(usage_dir, scheduler, "helm_usage_stats", &json!({ "range": "7d" }))?;
        return Ok(("application/json".to_owned(), serde_json::to_string_pretty(&val).unwrap_or_default()));
    }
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
    if uri == "helm://skills" {
        let list: Vec<Value> = builtin_skills()
            .into_iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "title": s.title,
                    "summary": s.summary,
                    "mcpUri": s.mcp_uri,
                    "sha256": s.sha256
                })
            })
            .collect();
        return Ok((
            "application/json".to_owned(),
            serde_json::to_string_pretty(&list).unwrap_or_default(),
        ));
    }
    if let Some(skill_id) = uri.strip_prefix("helm://skills/") {
        let skill = get_builtin_skill(skill_id)
            .ok_or_else(|| format!("SKILL_NOT_FOUND:{skill_id}"))?;
        return Ok(("text/markdown".to_owned(), skill.content));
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

#[cfg(test)]
pub fn handle_mcp_request(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    req: &Value,
) -> Option<Value> {
    handle_mcp_request_with_subs(usage_dir, scheduler, req, None)
}

pub fn handle_mcp_request_with_subs(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    req: &Value,
    subscriptions: Option<&Arc<Mutex<HashSet<String>>>>,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap();

    let result: Result<Value, (i32, String)> = match method {
        "initialize" => {
            record_mcp_heartbeat_throttled(usage_dir, "mcp-client", "initialize");
            let requested_version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            Ok(json!({
                "protocolVersion": requested_version,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "subscribe": true, "listChanged": false },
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
        "resources/subscribe" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("").trim();
            if uri.is_empty() {
                Err((-32602, "RESOURCE_URI_REQUIRED".to_owned()))
            } else {
                if let Some(subs) = subscriptions {
                    if let Ok(mut guard) = subs.lock() {
                        guard.insert(uri.to_owned());
                    }
                }
                Ok(json!({}))
            }
        }
        "resources/unsubscribe" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("").trim();
            if let Some(subs) = subscriptions {
                if let Ok(mut guard) = subs.lock() {
                    guard.remove(uri);
                }
            }
            Ok(json!({}))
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

const MAX_MCP_FRAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_MCP_HEADER_LINE_BYTES: usize = 8 * 1024;

fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            if out.is_empty() {
                return Ok(None);
            }
            return Ok(Some(out));
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if out.len().saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "MCP_LINE_TOO_LARGE",
                ));
            }
            out.extend_from_slice(&buf[..take]);
            reader.consume(take);
            return Ok(Some(out));
        }
        let chunk_len = buf.len();
        if out.len().saturating_add(chunk_len) > max_bytes {
            reader.consume(chunk_len);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MCP_LINE_TOO_LARGE",
            ));
        }
        out.extend_from_slice(buf);
        reader.consume(chunk_len);
    }
}

fn parse_header_kv(line: &str) -> Option<(String, &str)> {
    let (name, value) = line.split_once(':')?;
    let name_trimmed = name.trim();
    if name_trimmed.is_empty()
        || !name_trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    Some((name_trimmed.to_ascii_lowercase(), value.trim()))
}

fn read_mcp_frame<R: BufRead>(reader: &mut R) -> io::Result<Option<(String, bool)>> {
    loop {
        let Some(line_buf) = read_bounded_line(reader, MAX_MCP_FRAME_BYTES)? else {
            return Ok(None);
        };
        let text = String::from_utf8_lossy(&line_buf);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Standard LSP / MCP HTTP-style header block (case-insensitive Content-Length, allows preceding Content-Type).
        if !trimmed.starts_with('{') && !trimmed.starts_with('[') {
            if let Some((key, val)) = parse_header_kv(trimmed) {
                let mut content_length: Option<usize> = if key == "content-length" {
                    Some(
                        val.parse::<usize>()
                            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "MCP_INVALID_CONTENT_LENGTH"))?,
                    )
                } else {
                    None
                };
                let mut header_count = 1usize;
                loop {
                    let Some(hline) = read_bounded_line(reader, MAX_MCP_HEADER_LINE_BYTES)? else {
                        return Ok(None);
                    };
                    if hline.iter().all(|b| b.is_ascii_whitespace()) {
                        break;
                    }
                    header_count += 1;
                    if header_count > 32 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "MCP_TOO_MANY_HEADERS",
                        ));
                    }
                    let htext = String::from_utf8_lossy(&hline);
                    if let Some((hk, hv)) = parse_header_kv(htext.trim()) {
                        if hk == "content-length" {
                            content_length = Some(
                                hv.parse::<usize>().map_err(|_| {
                                    io::Error::new(
                                        io::ErrorKind::InvalidData,
                                        "MCP_INVALID_CONTENT_LENGTH",
                                    )
                                })?,
                            );
                        }
                    }
                }
                let Some(len) = content_length else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "MCP_MISSING_CONTENT_LENGTH",
                    ));
                };
                if len > MAX_MCP_FRAME_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "MCP_FRAME_TOO_LARGE",
                    ));
                }
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body)?;
                return Ok(Some((String::from_utf8_lossy(&body).into_owned(), true)));
            }
        }
        return Ok(Some((trimmed.to_owned(), false)));
    }
}

fn write_mcp_frame(out: &mut io::BufWriter<io::Stdout>, payload: &Value, use_content_length: bool) -> io::Result<()> {
    let body = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_owned());
    if use_content_length {
        write!(out, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    } else {
        writeln!(out, "{body}")?;
    }
    out.flush()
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
    let subscriptions: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let out_shared = Arc::new(Mutex::new(io::BufWriter::new(io::stdout())));
    let stop_watcher = Arc::new(AtomicBool::new(false));
    let framing_cl = Arc::new(AtomicBool::new(false));

    let watch_dir = usage_dir.clone();
    let watch_subs = subscriptions.clone();
    let watch_out = out_shared.clone();
    let watch_stop = stop_watcher.clone();
    let watch_cl = framing_cl.clone();
    let watcher_handle = std::thread::spawn(move || {
        let mut last_stamp = mesh_data_revision_stamp(&watch_dir);
        let mut last_sig_rev = load_health_signals_store(&watch_dir).revision;
        let mut tick: u64 = 0;
        while !watch_stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(500));
            if watch_stop.load(Ordering::Acquire) {
                break;
            }
            tick = tick.wrapping_add(1);
            let active_subs: Vec<String> = watch_subs
                .lock()
                .map(|g| g.iter().cloned().collect())
                .unwrap_or_default();
            if active_subs.is_empty() {
                continue;
            }
            if tick % 30 == 0 {
                refresh_observed_health_signals(&watch_dir);
            }
            if tick % 4 != 0 {
                continue;
            }
            let sig_rev = load_health_signals_store(&watch_dir).revision;
            let sig_changed = sig_rev != last_sig_rev;
            let stamp = mesh_data_revision_stamp(&watch_dir);
            let mesh_changed = stamp != last_stamp;
            if sig_changed {
                last_sig_rev = sig_rev;
            }
            if mesh_changed {
                last_stamp = stamp;
            }
            if sig_changed || mesh_changed {
                let use_cl = watch_cl.load(Ordering::Acquire);
                if let Ok(mut guard) = watch_out.lock() {
                    for uri in &active_subs {
                        let is_signal_uri =
                            uri == "helm://signals/inbox" || uri == "helm://health/live";
                        if is_signal_uri && !sig_changed {
                            continue;
                        }
                        if !is_signal_uri && !mesh_changed {
                            continue;
                        }
                        let note = json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/resources/updated",
                            "params": { "uri": uri }
                        });
                        if write_mcp_frame(&mut guard, &note, use_cl).is_err() {
                            watch_stop.store(true, Ordering::Release);
                            break;
                        }
                    }
                }
            }
        }
    });

    let stdin = io::stdin();
    let mut reader = io::BufReader::new(stdin.lock());
    loop {
        let frame = match read_mcp_frame(&mut reader) {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(_) => break,
        };
        let (raw, used_cl) = frame;
        if used_cl {
            framing_cl.store(true, Ordering::Release);
        }
        let Ok(req) = serde_json::from_str::<Value>(&raw) else {
            let err = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } });
            if let Ok(mut guard) = out_shared.lock() {
                let _ = write_mcp_frame(&mut guard, &err, used_cl);
            }
            continue;
        };
        if let Some(resp) = handle_mcp_request_with_subs(&usage_dir, &scheduler, &req, Some(&subscriptions)) {
            let write_err = out_shared
                .lock()
                .map_or(true, |mut guard| write_mcp_frame(&mut guard, &resp, used_cl).is_err());
            if write_err {
                break;
            }
        }
    }
    stop_watcher.store(true, Ordering::Release);
    let _ = watcher_handle.join();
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
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 55);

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

    #[test]
    fn mcp_server_discovers_projects_from_statistics_db_sessions() {
        let dir = tempdir().unwrap();
        let data = dir.path().join("usage");
        let repo = dir.path().join("session-only-repo");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&repo).unwrap();

        // Populate statistics.db with a session pointing at `repo` without workspace-projects.json.
        let mut store = usage_engine::store::Store::new(data.to_str().unwrap(), &json!({})).unwrap();
        let session_map = serde_json::json!({
            "codex:sess-1": {
                "agent": "codex",
                "sessionId": "sess-1",
                "cwd": repo.to_string_lossy(),
                "title": "Demo session",
                "at": "2026-12-25T10:00:00Z"
            }
        });
        let patch = serde_json::json!({ "sessions": session_map });
        store.replace_state_for_test(&patch).unwrap();
        drop(store);

        let scheduler = GovernanceScheduler::default();
        let listed = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 101, "method": "tools/call",
            "params": { "name": "helm_list_projects", "arguments": {} }
        })).unwrap();
        assert_eq!(listed["result"]["isError"], false);
        let listed_json: Value = serde_json::from_str(listed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(listed_json["total"], 1);
        let pid = listed_json["projects"][0]["projectId"].as_str().unwrap().to_owned();
        assert_eq!(listed_json["projects"][0]["name"], "session-only-repo");

        // Resolving strictly by `project_id` (no `cwd`) must succeed for session-discovered projects.
        let ctx = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 102, "method": "tools/call",
            "params": { "name": "helm_get_project_context", "arguments": { "project_id": pid } }
        })).unwrap();
        assert_eq!(ctx["result"]["isError"], false);
        let ctx_json: Value = serde_json::from_str(ctx["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ctx_json["project"]["name"], "session-only-repo");

        // Official skills resources must be exposed via MCP resources/read.
        let skills_idx = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 103, "method": "resources/read",
            "params": { "uri": "helm://skills" }
        })).unwrap();
        let skills_list: Value = serde_json::from_str(skills_idx["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(skills_list.as_array().unwrap().len(), 4);

        let skill_doc = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 104, "method": "resources/read",
            "params": { "uri": "helm://skills/helm-workspace" }
        })).unwrap();
        assert!(skill_doc["result"]["contents"][0]["text"].as_str().unwrap().contains("name: helm-workspace"));

        // P1 MCP tools: lesson_add -> get_project_context auto-injection -> handoff_build -> view_upsert/list/delete
        let les_res = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 105, "method": "tools/call",
            "params": {
                "name": "helm_lesson_add",
                "arguments": {
                    "project_id": pid,
                    "category": "ui",
                    "symptom": "空串 Select.Item 导致运行时报错",
                    "rule": "使用非空哨兵值代替空串选项"
                }
            }
        })).unwrap();
        assert_eq!(les_res["result"]["isError"], false);

        let ctx2 = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 106, "method": "tools/call",
            "params": { "name": "helm_get_project_context", "arguments": { "project_id": pid } }
        })).unwrap();
        let ctx2_json: Value = serde_json::from_str(ctx2["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ctx2_json["lessons"].as_array().unwrap().len(), 1);

        let handoff_res = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 107, "method": "tools/call",
            "params": { "name": "helm_handoff_build", "arguments": { "project_id": pid } }
        })).unwrap();
        assert_eq!(handoff_res["result"]["isError"], false);
        let handoff_json: Value = serde_json::from_str(handoff_res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(handoff_json["markdown"].as_str().unwrap().contains("使用非空哨兵值代替空串选项"));

        let view_res = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 108, "method": "tools/call",
            "params": {
                "name": "helm_view_upsert",
                "arguments": { "id": "mcp-v1", "project_id": pid, "title": "MCP View" }
            }
        })).unwrap();
        assert_eq!(view_res["result"]["isError"], false);
        let del_view = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 109, "method": "tools/call",
            "params": { "name": "helm_view_delete", "arguments": { "id": "mcp-v1" } }
        })).unwrap();
        assert_eq!(del_view["result"]["isError"], false);

        // P3 MCP tools: perf_autopsy_record -> perf_autopsy_list -> perf_autopsy_probe remote rejection
        let perf_rec = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 110, "method": "tools/call",
            "params": {
                "name": "helm_perf_autopsy_record",
                "arguments": {
                    "project_id": pid,
                    "group_key": "mcp-api",
                    "title": "MCP 性能实测",
                    "phase": "after",
                    "backend": { "sampleCount": 10, "p50Ms": 22.0, "p95Ms": 48.0 }
                }
            }
        })).unwrap();
        assert_eq!(perf_rec["result"]["isError"], false);

        let perf_list = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 111, "method": "tools/call",
            "params": { "name": "helm_perf_autopsy_list", "arguments": { "project_id": pid } }
        })).unwrap();
        assert_eq!(perf_list["result"]["isError"], false);
        let perf_list_json: Value = serde_json::from_str(perf_list["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(perf_list_json["evidenceCards"].as_array().unwrap().len(), 1);

        let perf_probe_bad = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 112, "method": "tools/call",
            "params": {
                "name": "helm_perf_autopsy_probe",
                "arguments": { "project_id": pid, "url": "https://example.com/api" }
            }
        })).unwrap();
        assert_eq!(perf_probe_bad["result"]["isError"], true);

        let rule_up = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 113, "method": "tools/call",
            "params": {
                "name": "helm_check_rule_upsert",
                "arguments": { "project_id": pid, "name": "自定义规则", "command": "echo ok", "agent": "antigravity" }
            }
        })).unwrap();
        assert_eq!(rule_up["result"]["isError"], false);
        let rule_json: Value = serde_json::from_str(rule_up["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(rule_json["requiresHumanTrust"], true);

        let rep_up = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 114, "method": "tools/call",
            "params": {
                "name": "helm_check_report_upsert",
                "arguments": { "project_id": pid, "name": "深色对比度审计", "summary": "发现 1 处对比度偏低", "agent": "claude" }
            }
        })).unwrap();
        assert_eq!(rep_up["result"]["isError"], false);

        let quota_dir = quota_dir_from_usage_dir(&data);
        fs::create_dir_all(&quota_dir).unwrap();
        fs::write(
            quota_dir.join("quota-accounts.json"),
            serde_json::to_vec(&json!({
                "schemaVersion": "QuotaAccountsV1",
                "experimentalEnabled": false,
                "accounts": [{
                    "id": "q1",
                    "provider": "antigravity",
                    "alias": "账号 2",
                    "sealedCredential": "NEVER_EXPOSE_CREDENTIAL",
                    "quota": { "windows": [{ "label": "Weekly", "remainingPct": 12.5 }] }
                }]
            })).unwrap(),
        ).unwrap();
        let quota_res = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 115, "method": "tools/call",
            "params": { "name": "helm_quota_overview", "arguments": {} }
        })).unwrap();
        assert_eq!(quota_res["result"]["isError"], false);
        let quota_text = quota_res["result"]["content"][0]["text"].as_str().unwrap();
        assert!(!quota_text.contains("NEVER_EXPOSE_CREDENTIAL"));
        assert!(quota_text.contains("12.5"));

        let health_res = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 116, "method": "tools/call",
            "params": { "name": "helm_app_health", "arguments": {} }
        })).unwrap();
        assert_eq!(health_res["result"]["isError"], false);
        let health_json: Value = serde_json::from_str(health_res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(health_json["activeSignalCount"].as_u64().unwrap() >= 1);

        let subs = Arc::new(Mutex::new(HashSet::new()));
        let sub_res = handle_mcp_request_with_subs(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 117, "method": "resources/subscribe",
            "params": { "uri": "helm://signals/inbox" }
        }), Some(&subs)).unwrap();
        assert!(sub_res.get("error").is_none());
        assert!(subs.lock().unwrap().contains("helm://signals/inbox"));

        let raw_bytes: &[u8] = b"\xff\xfe invalid\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\ncontent-Length: 2\r\n\r\n{}\n";
        let mut cursor = io::BufReader::new(raw_bytes);
        let (f1, cl1) = read_mcp_frame(&mut cursor).unwrap().unwrap();
        assert!(!cl1);
        assert!(f1.contains("invalid"));
        let (f2, cl2) = read_mcp_frame(&mut cursor).unwrap().unwrap();
        assert!(cl2);
        assert_eq!(f2, "{}");

        // Oversized Content-Length must reject cleanly without partial-read stream desync
        let huge_header = format!("Content-Length: {}\r\n\r\n{{}}", MAX_MCP_FRAME_BYTES + 1);
        let mut huge_cur = io::BufReader::new(huge_header.as_bytes());
        assert!(read_mcp_frame(&mut huge_cur).is_err());

        // Oversized unterminated NDJSON line must reject cleanly without OOM
        let huge_line = vec![b'a'; MAX_MCP_FRAME_BYTES + 16];
        let mut line_cur = io::BufReader::new(huge_line.as_slice());
        assert!(read_mcp_frame(&mut line_cur).is_err());

        // Fail-closed project_id validation on helm_signals_list
        let bad_sig = handle_mcp_request(&data, &scheduler, &json!({
            "jsonrpc": "2.0", "id": 118, "method": "tools/call",
            "params": { "name": "helm_signals_list", "arguments": { "project_id": "non-existent-proj-xyz" } }
        })).unwrap();
        assert_eq!(bad_sig["result"]["isError"], true);
    }
}
