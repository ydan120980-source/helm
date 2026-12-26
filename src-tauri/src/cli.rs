//! Headless, zero-WebView2 local CLI (`helm.exe --cli <group> <action> [flags...]`).
//!
//! Design guarantees:
//! - Runs strictly before Tauri/WebView2 initialization (<25ms cold start).
//! - Reuses `helm_agent_mesh`, `helm_governance`, `project_workspace`, `usage_engine`,
//!   and `crate::mcp_server` directly with zero duplicated business logic.
//! - Structured UTF-8 JSON to `stdout` by default (`--format md` for human-readable Markdown),
//!   diagnostics to `stderr`, and non-zero exit code on errors.
//! - All write subcommands support `--file <path>` and `--stdin` (UTF-8 with optional BOM strip)
//!   to avoid Windows PowerShell quoting/encoding pitfalls.

use crate::mcp_installer::{
    helm_executable_str, inspect_agent_mcp_statuses, inspect_skill_sync_targets,
    sync_skills_to_target,
};
use crate::mcp_server::{
    default_usage_dir, discover_registered_projects, execute_tool,
    resolve_optional_workspace_project_id, resolve_target,
};
use crate::view_resolver::{resolve_custom_view, resolve_project_root_from_id};
use helm_agent_mesh::{
    builtin_skills, delete_custom_view, export_skills_to_dir, get_custom_view, load_all_sessions,
    load_all_workspace_items, load_custom_views, load_project_sessions, load_workspace_items,
    reset_style_profile, set_custom_view_pin, ReviewSessionStatus, WorkspaceItemKind,
    WorkspaceItemStatus,
};
use helm_governance::{collect_worktree_changes, load_ledger, GovernanceScheduler};
use project_workspace::display_path;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::ExitCode;

const MAX_CLI_INPUT_BYTES: usize = 2 * 1024 * 1024;

#[cfg(all(windows, not(test)))]
fn try_attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dwProcessId: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // Safe best-effort attach for `windows_subsystem = "windows"` when invoked directly
    // from an interactive terminal; harmlessly ignored when stdout/stderr are already piped.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[derive(Debug, Default)]
struct ParsedFlags {
    values: HashMap<String, String>,
    bools: HashMap<String, bool>,
    positionals: Vec<String>,
}

impl ParsedFlags {
    fn parse(raw: &[String]) -> Self {
        let mut out = Self::default();
        let mut i = 0;
        while i < raw.len() {
            let arg = &raw[i];
            if let Some(stripped) = arg.strip_prefix("--") {
                if let Some((k, v)) = stripped.split_once('=') {
                    let key = k.to_ascii_lowercase();
                    if v.eq_ignore_ascii_case("true") {
                        out.bools.insert(key.clone(), true);
                    } else if v.eq_ignore_ascii_case("false") {
                        out.bools.insert(key.clone(), false);
                    }
                    out.values.insert(key, v.to_owned());
                } else {
                    let key = stripped.to_ascii_lowercase();
                    let next_is_val = raw
                        .get(i + 1)
                        .is_some_and(|next| !next.starts_with("--") && next != "-h");
                    let is_bool_only = matches!(
                        key.as_str(),
                        "json"
                            | "stdin"
                            | "force"
                            | "write"
                            | "include-closed"
                            | "only-pending-human"
                            | "pinned"
                            | "unpin"
                            | "help"
                    );
                    if !is_bool_only && next_is_val {
                        out.values.insert(key, raw[i + 1].clone());
                        i += 1;
                    } else {
                        out.bools.insert(key, true);
                    }
                }
            } else if arg == "-h" {
                out.bools.insert("help".to_owned(), true);
            } else {
                out.positionals.push(arg.clone());
            }
            i += 1;
        }
        out
    }

    fn str(&self, key: &str) -> Option<&str> {
        self.values
            .get(&key.to_ascii_lowercase())
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    fn flag(&self, key: &str) -> bool {
        let k = key.to_ascii_lowercase();
        if let Some(&b) = self.bools.get(&k) {
            return b;
        }
        self.values
            .get(&k)
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
    }

    fn format_md(&self) -> bool {
        self.str("format")
            .is_some_and(|f| f.eq_ignore_ascii_case("md") || f.eq_ignore_ascii_case("markdown"))
    }
}

fn strip_utf8_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

fn read_json_payload(flags: &ParsedFlags, stdin_override: Option<&str>) -> Result<Option<Value>, String> {
    if let Some(file_path) = flags.str("file") {
        let p = Path::new(file_path);
        let meta = fs::symlink_metadata(p).map_err(|_| format!("CLI_FILE_NOT_FOUND:{file_path}"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("CLI_FILE_INVALID".to_owned());
        }
        if meta.len() > MAX_CLI_INPUT_BYTES as u64 {
            return Err("CLI_INPUT_TOO_LARGE".to_owned());
        }
        let raw = fs::read_to_string(p).map_err(|_| format!("CLI_FILE_READ_FAILED:{file_path}"))?;
        let val: Value = serde_json::from_str(strip_utf8_bom(&raw))
            .map_err(|e| format!("CLI_INVALID_JSON:{e}"))?;
        return Ok(Some(val));
    }
    if flags.flag("stdin") {
        let raw = match stdin_override {
            Some(s) => s.to_owned(),
            None => {
                let mut buf = String::new();
                io::stdin()
                    .take((MAX_CLI_INPUT_BYTES + 1) as u64)
                    .read_to_string(&mut buf)
                    .map_err(|_| "CLI_STDIN_READ_FAILED".to_owned())?;
                if buf.len() > MAX_CLI_INPUT_BYTES {
                    return Err("CLI_INPUT_TOO_LARGE".to_owned());
                }
                buf
            }
        };
        let val: Value = serde_json::from_str(strip_utf8_bom(&raw))
            .map_err(|e| format!("CLI_INVALID_JSON:{e}"))?;
        return Ok(Some(val));
    }
    if let Some(inline) = flags.str("json-arg") {
        let val: Value = serde_json::from_str(strip_utf8_bom(inline))
            .map_err(|e| format!("CLI_INVALID_JSON:{e}"))?;
        return Ok(Some(val));
    }
    Ok(None)
}

fn help_json() -> Value {
    json!({
        "name": "helm --cli",
        "binary": helm_executable_str(),
        "groups": {
            "status": "helm --cli status [--cwd <dir>] [--project <id>] [--format json|md]",
            "project": "helm --cli project list | context [--cwd <dir>] [--project <id>] [--worktree <id>]",
            "workspace": "helm --cli workspace list|query|upsert|resolve|delete [flags] [--file <path> | --stdin]",
            "view": "helm --cli view list|get|save|delete|pin|resolve-data [flags] [--file <path> | --stdin]",
            "context": "helm --cli context inspect [--cwd <dir>] [--agent <id>] [--session <key>] [--hours 24]",
            "handoff": "helm --cli handoff build [--cwd <dir>] [--project <id>] [--session <key>] [--target-agent <id>] [--format md|json] [--write]",
            "lesson": "helm --cli lesson list|add|delete [--cwd <dir>] [--project <id>] [--category <cat>] [--file <path> | --stdin]",
            "visual-gate": "helm --cli visual-gate status|scan|set [--cwd <dir>] [--project <id>] [--mode advisory|blocking] [--stop-hook true|false] [--auto-lesson true|false] [--disabled-rules a,b] [--ignore-paths p1,p2]",
            "compare": "helm --cli compare list|open|promote-lesson [--cwd <dir>] [--project <id>] [--id <id>] [--title <text>] [--before-url <localhost>] [--after-url <localhost>] [--category <cat>] [--rule <text>]",
            "perf": "helm --cli perf list|record|probe [--cwd <dir>] [--project <id>] [--url <localhost>] [--runs 10] [--phase before|after] [--group <key>] [--title <text>] [--file <path> | --stdin]",
            "style": "helm --cli style get|propose|reset [--cwd <dir>] [--project <id>] [--file <path> | --stdin]",
            "review": "helm --cli review status|checks [--cwd <dir>] [--project <id>] [--tier quick|pre_commit|full]",
            "skills": "helm --cli skills list|export|sync [--dir <target>] [--target <id>] [--force]",
            "quota": "helm --cli quota [overview|alerts]",
            "stats": "helm --cli stats|usage [today|7d|30d|all]",
            "sources": "helm --cli sources",
            "sessions": "helm --cli sessions [search|detail] [--query <q>] [--agent <id>] [--cwd <dir>] [--session <key>]",
            "health": "helm --cli health",
            "signals": "helm --cli signals [list|all|ack] [--id <signal_id>] [--resolved true|false]"
        }
    })
}

fn render_status_markdown(v: &Value) -> String {
    let mut lines = vec!["# Helm Status".to_owned()];
    if let Some(proj) = v.get("project").and_then(Value::as_object) {
        let name = proj.get("name").and_then(Value::as_str).unwrap_or("-");
        let branch = proj.get("branch").and_then(Value::as_str).unwrap_or("-");
        let dirty = proj.get("dirtyCount").and_then(Value::as_u64).unwrap_or(0);
        let root = proj.get("root").and_then(Value::as_str).unwrap_or("-");
        lines.push(format!("- Project: `{name}` (`{branch}`, dirty: {dirty})"));
        lines.push(format!("- Root: `{root}`"));
    }
    let connected = v.get("connectedAgents").and_then(Value::as_u64).unwrap_or(0);
    let pending = v
        .get("pendingHumanDecisions")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let plans = v.get("activePlans").and_then(Value::as_u64).unwrap_or(0);
    let reviews = v.get("activeReviews").and_then(Value::as_u64).unwrap_or(0);
    lines.push(format!(
        "- Connected Agents: {connected} | Pending Decisions: {pending} | Active Plans: {plans} | Active Reviews: {reviews}"
    ));
    lines.join("\n")
}

fn render_skills_markdown(v: &Value) -> String {
    let mut lines = vec!["# Helm Built-in Skills (`helm-*`)".to_owned()];
    if let Some(arr) = v.get("skills").and_then(Value::as_array) {
        for item in arr {
            let id = item.get("id").and_then(Value::as_str).unwrap_or("");
            let title = item.get("title").and_then(Value::as_str).unwrap_or("");
            let summary = item.get("summary").and_then(Value::as_str).unwrap_or("");
            let uri = item.get("mcpUri").and_then(Value::as_str).unwrap_or("");
            lines.push(format!("- **{id}** ({title}) — {summary} (`{uri}`)"));
        }
    }
    lines.join("\n")
}

fn cmd_status(usage_dir: &Path, flags: &ParsedFlags) -> Result<(Value, Option<String>), String> {
    let cwd = flags.str("cwd");
    let pid = flags.str("project").or_else(|| flags.str("project-id"));
    let projects = discover_registered_projects(usage_dir);
    let resolved = if cwd.is_some() || pid.is_some() {
        resolve_target(usage_dir, pid, cwd, None).ok()
    } else {
        std::env::current_dir()
            .ok()
            .and_then(|d| resolve_target(usage_dir, None, d.to_str(), None).ok())
            .or_else(|| projects.first().cloned())
    };

    let focus_root = resolved
        .as_ref()
        .map(|p| p.root.as_path())
        .filter(|p| p.is_dir());
    let agents = inspect_agent_mcp_statuses(usage_dir, focus_root);
    let connected_agents: Vec<String> = agents
        .iter()
        .filter(|a| a.mcp_connected)
        .map(|a| a.agent.clone())
        .collect();

    let ws_items = match resolved.as_ref() {
        Some(p) => load_workspace_items(usage_dir, &p.id),
        None => load_all_workspace_items(usage_dir),
    };
    let pending_human = ws_items
        .iter()
        .filter(|i| i.status == WorkspaceItemStatus::PendingHuman)
        .count();
    let active_plans = ws_items
        .iter()
        .filter(|i| i.kind == WorkspaceItemKind::Plan && !i.status.is_closed())
        .count();
    let open_findings = ws_items
        .iter()
        .filter(|i| i.kind == WorkspaceItemKind::Finding && !i.status.is_closed())
        .count();

    let sessions = match resolved.as_ref() {
        Some(p) => load_project_sessions(usage_dir, &p.id),
        None => load_all_sessions(usage_dir),
    };
    let active_reviews = sessions
        .iter()
        .filter(|s| {
            !matches!(
                s.status,
                ReviewSessionStatus::SignedOff | ReviewSessionStatus::Cancelled
            )
        })
        .count();

    let project_json = resolved.as_ref().map(|p| {
        let dirty_count = if p.worktree_path.is_dir() {
            collect_worktree_changes(&p.worktree_path, None)
                .changed_files
                .len()
        } else {
            0
        };
        json!({
            "id": p.id,
            "name": p.name,
            "root": display_path(&p.root),
            "worktreeId": p.worktree_id,
            "branch": p.branch,
            "dirtyCount": dirty_count
        })
    });

    let ctx_summary = usage_engine::context_health::inspect_context_health(
        usage_dir,
        &usage_engine::context_health::ContextHealthFilter {
            cwd_prefix: focus_root.map(display_path),
            hours: Some(24),
            limit: Some(10),
            ..Default::default()
        },
    );

    let val = json!({
        "ok": true,
        "registeredProjects": projects.len(),
        "project": project_json,
        "connectedAgents": connected_agents.len(),
        "connectedAgentIds": connected_agents,
        "pendingHumanDecisions": pending_human,
        "activePlans": active_plans,
        "openFindings": open_findings,
        "activeReviews": active_reviews,
        "contextHealthAlerts": {
            "totalSessions": ctx_summary.total_sessions,
            "criticalCount": ctx_summary.critical_count,
            "compactSoonCount": ctx_summary.compact_soon_count,
            "cacheDropCount": ctx_summary.cache_drop_count
        }
    });
    let md = flags.format_md().then(|| render_status_markdown(&val));
    Ok((val, md))
}

fn cmd_project(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
) -> Result<(Value, Option<String>), String> {
    match action {
        "list" | "ls" => {
            let val = execute_tool(usage_dir, scheduler, "helm_list_projects", &json!({}))?;
            Ok((val, None))
        }
        "context" | "ctx" => {
            let mut args = Map::new();
            if let Some(c) = flags.str("cwd") {
                args.insert("cwd".to_owned(), json!(c));
            }
            if let Some(p) = flags.str("project").or_else(|| flags.str("project-id")) {
                args.insert("project_id".to_owned(), json!(p));
            }
            if let Some(w) = flags.str("worktree").or_else(|| flags.str("worktree-id")) {
                args.insert("worktree_id".to_owned(), json!(w));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_get_project_context",
                &Value::Object(args),
            )?;
            Ok((val, None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:project {action}")),
    }
}

fn merge_scope_flags(obj: &mut Map<String, Value>, flags: &ParsedFlags) {
    if !obj.contains_key("cwd") {
        if let Some(c) = flags.str("cwd") {
            obj.insert("cwd".to_owned(), json!(c));
        }
    }
    if !obj.contains_key("project_id") && !obj.contains_key("projectId") {
        if let Some(p) = flags.str("project").or_else(|| flags.str("project-id")) {
            obj.insert("project_id".to_owned(), json!(p));
        }
    }
    if !obj.contains_key("worktree_id") && !obj.contains_key("worktreeId") {
        if let Some(w) = flags.str("worktree").or_else(|| flags.str("worktree-id")) {
            obj.insert("worktree_id".to_owned(), json!(w));
        }
    }
}

fn cmd_workspace(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
    stdin_override: Option<&str>,
) -> Result<(Value, Option<String>), String> {
    match action {
        "list" | "ls" | "query" => {
            let mut args = Map::new();
            merge_scope_flags(&mut args, flags);
            if let Some(k) = flags.str("kind") {
                args.insert("kind".to_owned(), json!(k));
            }
            if let Some(tp) = flags.str("target-page").or_else(|| flags.str("page")) {
                args.insert("target_page".to_owned(), json!(tp));
            }
            if flags.flag("include-closed") {
                args.insert("include_closed".to_owned(), json!(true));
            }
            if flags.flag("only-pending-human") {
                args.insert("only_pending_human".to_owned(), json!(true));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_workspace_query",
                &Value::Object(args),
            )?;
            Ok((val, None))
        }
        "upsert" | "save" => {
            let mut obj = match read_json_payload(flags, stdin_override)? {
                Some(Value::Object(map)) => map,
                Some(_) => return Err("CLI_JSON_OBJECT_REQUIRED".to_owned()),
                None => Map::new(),
            };
            merge_scope_flags(&mut obj, flags);
            for (flag_key, json_key) in [
                ("id", "id"),
                ("kind", "kind"),
                ("title", "title"),
                ("summary", "summary"),
                ("target-page", "target_page"),
                ("slot", "slot"),
                ("priority", "priority"),
                ("status", "status"),
                ("agent", "agent"),
            ] {
                if !obj.contains_key(json_key) {
                    if let Some(v) = flags.str(flag_key) {
                        obj.insert(json_key.to_owned(), json!(v));
                    }
                }
            }
            if !obj.contains_key("agent") {
                obj.insert("agent".to_owned(), json!("helm-cli"));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_workspace_upsert",
                &Value::Object(obj),
            )?;
            Ok((val, None))
        }
        "resolve" => {
            let mut obj = match read_json_payload(flags, stdin_override)? {
                Some(Value::Object(map)) => map,
                Some(_) => return Err("CLI_JSON_OBJECT_REQUIRED".to_owned()),
                None => Map::new(),
            };
            merge_scope_flags(&mut obj, flags);
            if !obj.contains_key("id") {
                if let Some(id) = flags.str("id").or_else(|| flags.positionals.first().map(String::as_str)) {
                    obj.insert("id".to_owned(), json!(id));
                }
            }
            if !obj.contains_key("status") {
                if let Some(s) = flags.str("status") {
                    obj.insert("status".to_owned(), json!(s));
                }
            }
            if !obj.contains_key("chosen_option_id") {
                if let Some(o) = flags.str("option").or_else(|| flags.str("chosen-option")) {
                    obj.insert("chosen_option_id".to_owned(), json!(o));
                }
            }
            if !obj.contains_key("user_note") {
                if let Some(n) = flags.str("note") {
                    obj.insert("user_note".to_owned(), json!(n));
                }
            }
            if !obj.contains_key("step_id") {
                if let Some(step) = flags.str("step").or_else(|| flags.str("step-id")) {
                    obj.insert("step_id".to_owned(), json!(step));
                }
            }
            if !obj.contains_key("step_done") {
                if let Some(done_str) = flags.str("done") {
                    let b = done_str.eq_ignore_ascii_case("true") || done_str == "1";
                    obj.insert("step_done".to_owned(), json!(b));
                } else if flags.flag("done") {
                    obj.insert("step_done".to_owned(), json!(true));
                }
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_workspace_resolve",
                &Value::Object(obj),
            )?;
            Ok((val, None))
        }
        "delete" | "rm" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            let id = flags
                .str("id")
                .or_else(|| flags.positionals.first().map(String::as_str))
                .ok_or_else(|| "CLI_MISSING_FLAG:--id".to_owned())?;
            obj.insert("id".to_owned(), json!(id));
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_workspace_delete",
                &Value::Object(obj),
            )?;
            Ok((val, None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:workspace {action}")),
    }
}

fn cmd_style(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
    stdin_override: Option<&str>,
) -> Result<(Value, Option<String>), String> {
    match action {
        "get" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            let val = execute_tool(usage_dir, scheduler, "helm_style_get", &Value::Object(obj))?;
            Ok((val, None))
        }
        "propose" => {
            let mut obj = match read_json_payload(flags, stdin_override)? {
                Some(Value::Object(map)) => map,
                Some(_) => return Err("CLI_JSON_OBJECT_REQUIRED".to_owned()),
                None => return Err("CLI_MISSING_PAYLOAD: pass --file <path> or --stdin".to_owned()),
            };
            merge_scope_flags(&mut obj, flags);
            if !obj.contains_key("agent") {
                obj.insert("agent".to_owned(), json!("helm-cli"));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_style_propose",
                &Value::Object(obj),
            )?;
            Ok((val, None))
        }
        "reset" => {
            let pid = resolve_optional_workspace_project_id(
                usage_dir,
                flags.str("project").or_else(|| flags.str("project-id")),
                flags.str("cwd"),
                flags.str("worktree"),
            )?;
            let state = reset_style_profile(usage_dir, pid.as_deref())?;
            Ok((json!({ "ok": true, "styleConfig": state }), None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:style {action}")),
    }
}

fn cmd_review(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
) -> Result<(Value, Option<String>), String> {
    match action {
        "status" => {
            let pid = resolve_optional_workspace_project_id(
                usage_dir,
                flags.str("project").or_else(|| flags.str("project-id")),
                flags.str("cwd"),
                flags.str("worktree"),
            )?;
            let sessions = match pid.as_deref() {
                Some(id) => load_project_sessions(usage_dir, id),
                None => load_all_sessions(usage_dir),
            };
            let ledger = pid
                .as_deref()
                .map(|id| load_ledger(usage_dir, id))
                .unwrap_or_default();
            Ok((
                json!({
                    "ok": true,
                    "projectId": pid,
                    "sessions": sessions,
                    "recentGovernanceRuns": ledger.into_iter().take(10).collect::<Vec<_>>()
                }),
                None,
            ))
        }
        "checks" | "run-checks" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            if let Some(tier) = flags.str("tier") {
                obj.insert("tier".to_owned(), json!(tier));
            }
            let val = execute_tool(usage_dir, scheduler, "helm_run_checks", &Value::Object(obj))?;
            Ok((val, None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:review {action}")),
    }
}

fn cmd_skills(
    usage_dir: &Path,
    action: &str,
    flags: &ParsedFlags,
) -> Result<(Value, Option<String>), String> {
    match action {
        "list" | "ls" => {
            let skills = builtin_skills();
            let targets = inspect_skill_sync_targets(usage_dir, None);
            let val = json!({
                "ok": true,
                "skills": skills.iter().map(|s| json!({
                    "id": s.id,
                    "title": s.title,
                    "summary": s.summary,
                    "mcpUri": s.mcp_uri,
                    "sha256": s.sha256
                })).collect::<Vec<_>>(),
                "targets": targets
            });
            let md = flags.format_md().then(|| render_skills_markdown(&val));
            Ok((val, md))
        }
        "export" => {
            let dir = flags
                .str("dir")
                .or_else(|| flags.positionals.first().map(String::as_str))
                .ok_or_else(|| "CLI_MISSING_FLAG:--dir".to_owned())?;
            let report = export_skills_to_dir(
                usage_dir,
                "custom-dir",
                Path::new(dir),
                flags.flag("force"),
            )?;
            Ok((json!({ "ok": report.errors.is_empty(), "report": report }), None))
        }
        "sync" => {
            let target = flags
                .str("target")
                .or_else(|| flags.positionals.first().map(String::as_str))
                .unwrap_or("shared-agents");
            let report = sync_skills_to_target(usage_dir, None, target, flags.flag("force"))?;
            Ok((json!({ "ok": report.errors.is_empty(), "report": report }), None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:skills {action}")),
    }
}

fn cmd_view(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
    stdin_override: Option<&str>,
) -> Result<(Value, Option<String>), String> {
    match action {
        "list" | "ls" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            let val = execute_tool(usage_dir, scheduler, "helm_view_list", &Value::Object(obj))?;
            Ok((val, None))
        }
        "get" => {
            let id = flags
                .str("id")
                .or_else(|| flags.positionals.first().map(String::as_str))
                .ok_or_else(|| "CLI_MISSING_FLAG:--id".to_owned())?;
            let view = get_custom_view(usage_dir, id)
                .ok_or_else(|| format!("VIEW_NOT_FOUND:{id}"))?;
            Ok((serde_json::to_value(view).unwrap_or_else(|_| json!({})), None))
        }
        "save" | "upsert" => {
            let mut obj = match read_json_payload(flags, stdin_override)? {
                Some(Value::Object(map)) => map,
                Some(_) => return Err("CLI_JSON_OBJECT_REQUIRED".to_owned()),
                None => Map::new(),
            };
            merge_scope_flags(&mut obj, flags);
            for (flag_key, json_key) in [
                ("id", "id"),
                ("title", "title"),
                ("description", "description"),
                ("icon", "icon"),
                ("scope", "scope"),
                ("agent", "agent"),
            ] {
                if !obj.contains_key(json_key) {
                    if let Some(v) = flags.str(flag_key) {
                        obj.insert(json_key.to_owned(), json!(v));
                    }
                }
            }
            if !obj.contains_key("agent") {
                obj.insert("agent".to_owned(), json!("helm-cli"));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_view_upsert",
                &Value::Object(obj),
            )?;
            Ok((val, None))
        }
        "delete" | "rm" => {
            let id = flags
                .str("id")
                .or_else(|| flags.positionals.first().map(String::as_str))
                .ok_or_else(|| "CLI_MISSING_FLAG:--id".to_owned())?;
            let removed = delete_custom_view(usage_dir, id)?;
            Ok((json!({ "ok": true, "id": id, "removed": removed }), None))
        }
        "pin" => {
            let id = flags
                .str("id")
                .or_else(|| flags.positionals.first().map(String::as_str))
                .ok_or_else(|| "CLI_MISSING_FLAG:--id".to_owned())?;
            let pinned = if flags.flag("unpin") { false } else { true };
            let updated = set_custom_view_pin(usage_dir, id, pinned)?;
            Ok((
                json!({ "ok": true, "view": updated }),
                None,
            ))
        }
        "resolve-data" | "resolve" => {
            let id = flags
                .str("id")
                .or_else(|| flags.positionals.first().map(String::as_str))
                .ok_or_else(|| "CLI_MISSING_FLAG:--id".to_owned())?;
            let view = get_custom_view(usage_dir, id)
                .ok_or_else(|| format!("VIEW_NOT_FOUND:{id}"))?;
            let target = if flags.str("cwd").is_some()
                || flags.str("project").is_some()
                || flags.str("project-id").is_some()
            {
                resolve_target(
                    usage_dir,
                    flags.str("project").or_else(|| flags.str("project-id")),
                    flags.str("cwd"),
                    flags.str("worktree"),
                )
                .ok()
            } else {
                None
            };
            let active_pid = target
                .as_ref()
                .map(|t| t.id.clone())
                .or_else(|| view.project_id.clone());
            let active_root = target
                .as_ref()
                .map(|t| t.root.clone())
                .or_else(|| {
                    active_pid
                        .as_deref()
                        .and_then(|pid| resolve_project_root_from_id(usage_dir, pid))
                });
            let resolved = resolve_custom_view(
                usage_dir,
                &view,
                active_pid.as_deref(),
                active_root.as_deref(),
            );
            Ok((serde_json::to_value(resolved).unwrap_or_else(|_| json!({})), None))
        }
        _ => {
            let _ = load_custom_views(usage_dir, None);
            Err(format!("CLI_UNKNOWN_SUBCOMMAND:view {action}"))
        }
    }
}

fn cmd_context(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
) -> Result<(Value, Option<String>), String> {
    match action {
        "" | "inspect" | "status" => {
            let mut obj = Map::new();
            if let Some(c) = flags.str("cwd") {
                obj.insert("cwd".to_owned(), json!(c));
            }
            if let Some(a) = flags.str("agent") {
                obj.insert("agent".to_owned(), json!(a));
            }
            if let Some(s) = flags.str("session").or_else(|| flags.str("session-key")) {
                obj.insert("session_key".to_owned(), json!(s));
            }
            if let Some(h) = flags.str("hours").and_then(|v| v.parse::<u64>().ok()) {
                obj.insert("hours".to_owned(), json!(h));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_context_inspect",
                &Value::Object(obj),
            )?;
            Ok((val, None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:context {action}")),
    }
}

fn cmd_handoff(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
) -> Result<(Value, Option<String>), String> {
    match action {
        "" | "build" | "generate" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            if let Some(s) = flags.str("session").or_else(|| flags.str("session-key")) {
                obj.insert("session_key".to_owned(), json!(s));
            }
            if let Some(t) = flags.str("target-agent").or_else(|| flags.str("target")) {
                obj.insert("target_agent".to_owned(), json!(t));
            }
            if flags.flag("write") {
                obj.insert("write".to_owned(), json!(true));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_handoff_build",
                &Value::Object(obj),
            )?;
            let md = flags
                .format_md()
                .then(|| val.get("markdown").and_then(Value::as_str).unwrap_or("").to_owned());
            Ok((val, md))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:handoff {action}")),
    }
}

fn cmd_lesson(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
    stdin_override: Option<&str>,
) -> Result<(Value, Option<String>), String> {
    match action {
        "list" | "ls" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            if let Some(c) = flags.str("category") {
                obj.insert("category".to_owned(), json!(c));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_lesson_list",
                &Value::Object(obj),
            )?;
            Ok((val, None))
        }
        "add" | "save" => {
            let mut obj = match read_json_payload(flags, stdin_override)? {
                Some(Value::Object(map)) => map,
                Some(_) => return Err("CLI_JSON_OBJECT_REQUIRED".to_owned()),
                None => Map::new(),
            };
            merge_scope_flags(&mut obj, flags);
            for (flag_key, json_key) in [
                ("id", "id"),
                ("scope", "scope"),
                ("category", "category"),
                ("symptom", "symptom"),
                ("rule", "rule"),
                ("agent", "agent"),
                ("session", "session_key"),
            ] {
                if !obj.contains_key(json_key) {
                    if let Some(v) = flags.str(flag_key) {
                        obj.insert(json_key.to_owned(), json!(v));
                    }
                }
            }
            if !obj.contains_key("trigger_paths") && !obj.contains_key("triggerPaths") {
                if let Some(t) = flags.str("trigger").or_else(|| flags.str("trigger-paths")) {
                    let paths: Vec<String> = t
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                    obj.insert("trigger_paths".to_owned(), json!(paths));
                }
            }
            if !obj.contains_key("agent") {
                obj.insert("agent".to_owned(), json!("helm-cli"));
            }
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_lesson_add",
                &Value::Object(obj),
            )?;
            Ok((val, None))
        }
        "delete" | "rm" => {
            let id = flags
                .str("id")
                .or_else(|| flags.positionals.first().map(String::as_str))
                .ok_or_else(|| "CLI_MISSING_FLAG:--id".to_owned())?;
            let val = execute_tool(
                usage_dir,
                scheduler,
                "helm_lesson_delete",
                &json!({ "id": id }),
            )?;
            Ok((val, None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:lesson {action}")),
    }
}

fn cmd_visual_gate(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
) -> Result<(Value, Option<String>), String> {
    match action {
        "" | "status" | "get" | "scan" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            obj.insert("scan".to_owned(), json!(action == "scan" || action.is_empty() || action == "status"));
            let val = execute_tool(usage_dir, scheduler, "helm_visual_gate_get", &Value::Object(obj))?;
            Ok((val, None))
        }
        "set" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            if let Some(m) = flags.str("mode") {
                obj.insert("mode".to_owned(), json!(m));
            }
            if let Some(v) = flags.str("stop-hook") {
                obj.insert("stop_hook_enabled".to_owned(), json!(v.eq_ignore_ascii_case("true") || v == "1"));
            }
            if let Some(v) = flags.str("auto-lesson") {
                obj.insert("auto_record_lesson".to_owned(), json!(v.eq_ignore_ascii_case("true") || v == "1"));
            }
            if let Some(raw) = flags.str("disabled-rules") {
                let list: Vec<String> = raw
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                obj.insert("disabled_rules".to_owned(), json!(list));
            }
            if let Some(raw) = flags.str("ignore-paths") {
                let list: Vec<String> = raw
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
                obj.insert("ignore_paths".to_owned(), json!(list));
            }
            let val = execute_tool(usage_dir, scheduler, "helm_visual_gate_set", &Value::Object(obj))?;
            Ok((val, None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:visual-gate {action}")),
    }
}

fn cmd_compare(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
) -> Result<(Value, Option<String>), String> {
    match action {
        "" | "list" | "ls" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            let val = execute_tool(usage_dir, scheduler, "helm_compare_session_list", &Value::Object(obj))?;
            Ok((val, None))
        }
        "open" | "save" | "upsert" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            if let Some(id) = flags.str("id") {
                obj.insert("id".to_owned(), json!(id));
            }
            if let Some(t) = flags.str("title") {
                obj.insert("title".to_owned(), json!(t));
            }
            if let Some(u) = flags.str("before-url") {
                obj.insert("before_url".to_owned(), json!(u));
            }
            if let Some(u) = flags.str("after-url") {
                obj.insert("after_url".to_owned(), json!(u));
            }
            if let Some(r) = flags.str("rate").and_then(|s| s.parse::<f64>().ok()) {
                obj.insert("playback_rate".to_owned(), json!(r));
            }
            let val = execute_tool(usage_dir, scheduler, "helm_compare_session_upsert", &Value::Object(obj))?;
            Ok((val, None))
        }
        "promote-lesson" | "promote" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            let id = flags
                .str("id")
                .or_else(|| flags.str("item-id"))
                .ok_or_else(|| "CLI_MISSING_FLAG:--id".to_owned())?;
            obj.insert("item_id".to_owned(), json!(id));
            if let Some(c) = flags.str("category") {
                obj.insert("category".to_owned(), json!(c));
            }
            if let Some(r) = flags.str("rule") {
                obj.insert("rule".to_owned(), json!(r));
            }
            let val = execute_tool(usage_dir, scheduler, "helm_finding_promote_lesson", &Value::Object(obj))?;
            Ok((val, None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:compare {action}")),
    }
}

fn cmd_perf(
    usage_dir: &Path,
    scheduler: &GovernanceScheduler,
    action: &str,
    flags: &ParsedFlags,
    stdin_override: Option<&str>,
) -> Result<(Value, Option<String>), String> {
    match action {
        "" | "list" | "ls" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            let val = execute_tool(usage_dir, scheduler, "helm_perf_autopsy_list", &Value::Object(obj))?;
            Ok((val, None))
        }
        "record" | "save" => {
            let mut obj = match read_json_payload(flags, stdin_override)? {
                Some(Value::Object(m)) => m,
                Some(_) => return Err("CLI_JSON_MUST_BE_OBJECT".to_owned()),
                None => Map::new(),
            };
            merge_scope_flags(&mut obj, flags);
            if let Some(g) = flags.str("group") {
                obj.insert("group_key".to_owned(), json!(g));
            }
            if let Some(t) = flags.str("title") {
                obj.insert("title".to_owned(), json!(t));
            }
            if let Some(p) = flags.str("phase") {
                obj.insert("phase".to_owned(), json!(p));
            }
            let val = execute_tool(usage_dir, scheduler, "helm_perf_autopsy_record", &Value::Object(obj))?;
            Ok((val, None))
        }
        "probe" => {
            let mut obj = Map::new();
            merge_scope_flags(&mut obj, flags);
            let url = flags
                .str("url")
                .ok_or_else(|| "CLI_MISSING_FLAG:--url".to_owned())?;
            obj.insert("url".to_owned(), json!(url));
            if let Some(r) = flags.str("runs").and_then(|s| s.parse::<u64>().ok()) {
                obj.insert("runs".to_owned(), json!(r));
            }
            if let Some(p) = flags.str("phase") {
                obj.insert("phase".to_owned(), json!(p));
            }
            if let Some(g) = flags.str("group") {
                obj.insert("group_key".to_owned(), json!(g));
            }
            if let Some(t) = flags.str("title") {
                obj.insert("title".to_owned(), json!(t));
            }
            let val = execute_tool(usage_dir, scheduler, "helm_perf_autopsy_probe", &Value::Object(obj))?;
            Ok((val, None))
        }
        _ => Err(format!("CLI_UNKNOWN_SUBCOMMAND:perf {action}")),
    }
}

/// Pure, testable CLI dispatcher (`args` are tokens strictly after `--cli`).
/// Returns `(exit_code, stdout_text, stderr_text)`.
pub(crate) fn run_cli_args(
    usage_dir: &Path,
    args: &[String],
    stdin_override: Option<&str>,
) -> (i32, String, String) {
    if args.is_empty()
        || matches!(
            args[0].as_str(),
            "help" | "--help" | "-h" | "-?"
        )
    {
        let body = serde_json::to_string_pretty(&help_json()).unwrap_or_default();
        return (0, body, String::new());
    }

    let group = args[0].to_ascii_lowercase();
    let (action, flag_slice) = if args.len() >= 2 && !args[1].starts_with('-') {
        (args[1].to_ascii_lowercase(), &args[2..])
    } else {
        (String::new(), &args[1..])
    };
    let flags = ParsedFlags::parse(flag_slice);
    if flags.flag("help") {
        let body = serde_json::to_string_pretty(&help_json()).unwrap_or_default();
        return (0, body, String::new());
    }

    let scheduler = GovernanceScheduler::default();
    let result: Result<(Value, Option<String>), String> = match group.as_str() {
        "status" => cmd_status(usage_dir, &flags),
        "project" | "projects" => cmd_project(usage_dir, &scheduler, &action, &flags),
        "workspace" | "ws" => cmd_workspace(usage_dir, &scheduler, &action, &flags, stdin_override),
        "style" => cmd_style(usage_dir, &scheduler, &action, &flags, stdin_override),
        "review" => cmd_review(usage_dir, &scheduler, &action, &flags),
        "skills" | "skill" => cmd_skills(usage_dir, &action, &flags),
        "view" | "views" => cmd_view(usage_dir, &scheduler, &action, &flags, stdin_override),
        "context" => cmd_context(usage_dir, &scheduler, &action, &flags),
        "handoff" => cmd_handoff(usage_dir, &scheduler, &action, &flags),
        "lesson" | "lessons" => cmd_lesson(usage_dir, &scheduler, &action, &flags, stdin_override),
        "visual-gate" | "visual_gate" | "vgate" => cmd_visual_gate(usage_dir, &scheduler, &action, &flags),
        "compare" => cmd_compare(usage_dir, &scheduler, &action, &flags),
        "perf" | "perf-autopsy" => cmd_perf(usage_dir, &scheduler, &action, &flags, stdin_override),
        "quota" => {
            let tool = if action == "alerts" { "helm_quota_alerts" } else { "helm_quota_overview" };
            execute_tool(usage_dir, &scheduler, tool, &json!({})).map(|v| (v, None))
        }
        "stats" | "usage" => {
            let range = if action.is_empty() {
                flags.str("range").unwrap_or("7d")
            } else {
                action.as_str()
            };
            execute_tool(usage_dir, &scheduler, "helm_usage_stats", &json!({ "range": range })).map(|v| (v, None))
        }
        "sources" => execute_tool(usage_dir, &scheduler, "helm_usage_sources_health", &json!({})).map(|v| (v, None)),
        "sessions" => {
            if action == "detail" || action == "get" {
                let sk = flags.str("session").or_else(|| flags.str("key")).unwrap_or("");
                execute_tool(usage_dir, &scheduler, "helm_session_detail", &json!({ "session_key": sk })).map(|v| (v, None))
            } else {
                let mut obj = Map::new();
                if let Some(q) = flags.str("query") { obj.insert("query".to_owned(), json!(q)); }
                if let Some(a) = flags.str("agent") { obj.insert("agent".to_owned(), json!(a)); }
                if let Some(c) = flags.str("cwd") { obj.insert("cwd".to_owned(), json!(c)); }
                execute_tool(usage_dir, &scheduler, "helm_sessions_search", &Value::Object(obj)).map(|v| (v, None))
            }
        }
        "health" => execute_tool(usage_dir, &scheduler, "helm_app_health", &json!({})).map(|v| (v, None)),
        "signals" => {
            if action == "ack" {
                let id = flags.str("id").unwrap_or("");
                let mut args = json!({ "signal_id": id, "acked": true });
                if let Some(res_str) = flags.str("resolved") {
                    let resolved = matches!(res_str.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
                    args["resolved"] = json!(resolved);
                }
                execute_tool(usage_dir, &scheduler, "helm_signals_ack", &args).map(|v| (v, None))
            } else {
                execute_tool(usage_dir, &scheduler, "helm_signals_list", &json!({ "include_resolved": action == "all" })).map(|v| (v, None))
            }
        }
        _ => Err(format!("CLI_UNKNOWN_GROUP:{group}")),
    };

    match result {
        Ok((_val, Some(md))) => (0, md, String::new()),
        Ok((val, None)) => (
            0,
            serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".to_owned()),
            String::new(),
        ),
        Err(err) => (
            1,
            String::new(),
            serde_json::to_string(&json!({ "ok": false, "error": err }))
                .unwrap_or_else(|_| err),
        ),
    }
}

pub fn maybe_run_from_args() -> Option<ExitCode> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().map(String::as_str) != Some("--cli") {
        return None;
    }

    #[cfg(all(windows, not(test)))]
    try_attach_parent_console();

    let Some(usage_dir) = default_usage_dir() else {
        let _ = writeln!(io::stderr(), "{{\"ok\":false,\"error\":\"USAGE_DIR_UNAVAILABLE\"}}");
        return Some(ExitCode::FAILURE);
    };

    let (code, stdout_text, stderr_text) = run_cli_args(&usage_dir, &raw[1..], None);
    if !stdout_text.is_empty() {
        let _ = writeln!(io::stdout(), "{stdout_text}");
        let _ = io::stdout().flush();
    }
    if !stderr_text.is_empty() {
        let _ = writeln!(io::stderr(), "{stderr_text}");
        let _ = io::stderr().flush();
    }
    if code == 0 {
        Some(ExitCode::SUCCESS)
    } else {
        Some(ExitCode::from(code.clamp(1, 255) as u8))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn cli_end_to_end_status_workspace_stdin_bom_file_style_and_skills_export() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        let repo = tmp.path().join("demo-repo");
        let export_dir = tmp.path().join("exported-skills");
        fs::create_dir_all(&usage).unwrap();
        fs::create_dir_all(&repo).unwrap();
        let repo_str = repo.to_string_lossy().into_owned();

        // 1. status json & md
        let (code, out, err) = run_cli_args(&usage, &vec_s(&["status", "--cwd", &repo_str]), None);
        assert_eq!(code, 0, "stderr={err}");
        let st: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(st["ok"], true);
        assert_eq!(st["project"]["name"], "demo-repo");

        let (code_md, out_md, _) = run_cli_args(
            &usage,
            &vec_s(&["status", "--cwd", &repo_str, "--format", "md"]),
            None,
        );
        assert_eq!(code_md, 0);
        assert!(out_md.contains("# Helm Status"));

        // 2. workspace upsert via --stdin (with UTF-8 BOM) -> query -> resolve -> delete
        let bom_payload = format!(
            "\u{feff}{{\"id\":\"cli-plan-1\",\"cwd\":\"{}\",\"kind\":\"plan\",\"title\":\"P1-A CLI Test\",\"summary\":\"verify stdin\"}}",
            repo_str.replace('\\', "\\\\")
        );
        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["workspace", "upsert", "--stdin"]),
            Some(&bom_payload),
        );
        assert_eq!(code, 0, "stderr={err}");
        let up: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(up["id"], "cli-plan-1");

        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["workspace", "query", "--cwd", &repo_str, "--kind", "plan"]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        let q: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(q["count"], 1);

        // 3. workspace upsert via --file
        let payload_file = tmp.path().join("todo.json");
        fs::write(
            &payload_file,
            "\u{feff}{\"id\":\"cli-todo-1\",\"kind\":\"todo\",\"title\":\"From File\"}",
        )
        .unwrap();
        let (code, _, err) = run_cli_args(
            &usage,
            &vec_s(&[
                "workspace",
                "upsert",
                "--cwd",
                &repo_str,
                "--file",
                &payload_file.to_string_lossy(),
            ]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");

        let (code, _, err) = run_cli_args(
            &usage,
            &vec_s(&[
                "workspace",
                "delete",
                "--cwd",
                &repo_str,
                "--id",
                "cli-todo-1",
            ]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");

        // 4. skills list & export
        let (code, out, err) = run_cli_args(&usage, &vec_s(&["skills", "list"]), None);
        assert_eq!(code, 0, "stderr={err}");
        let sk: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(sk["skills"].as_array().unwrap().len(), 4);

        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["skills", "export", "--dir", &export_dir.to_string_lossy()]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        let ex: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(ex["report"]["written"].as_array().unwrap().len(), 4);
        assert!(export_dir.join("helm-workspace").join("SKILL.md").is_file());

        // 4b. custom views roundtrip via --stdin -> list -> resolve-data -> pin -> delete
        let view_payload = format!(
            "{{\"id\":\"cli-view-1\",\"title\":\"质量仪表盘\",\"cwd\":\"{}\",\"refresh\":{{\"mode\":\"interval\",\"intervalSec\":10}},\"dataSources\":[{{\"source\":\"workspace_items\"}}]}}",
            repo_str.replace('\\', "\\\\")
        );
        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["view", "save", "--stdin"]),
            Some(&view_payload),
        );
        assert_eq!(code, 0, "stderr={err}");
        let saved_v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(saved_v["id"], "cli-view-1");
        assert_eq!(saved_v["refresh"]["intervalSec"], 30);

        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["view", "resolve-data", "--id", "cli-view-1", "--cwd", &repo_str]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        let res_v: Value = serde_json::from_str(&out).unwrap();
        assert!(!res_v["resolvedBlocks"].as_array().unwrap().is_empty());

        let (code, out, err) = run_cli_args(&usage, &vec_s(&["view", "pin", "--id", "cli-view-1"]), None);
        assert_eq!(code, 0, "stderr={err}");
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["view"]["pinned"], true);

        let (code, _, err) = run_cli_args(&usage, &vec_s(&["view", "delete", "--id", "cli-view-1"]), None);
        assert_eq!(code, 0, "stderr={err}");

        // 4c. lessons add -> list -> handoff build --format md --write -> context inspect
        let lesson_payload = format!(
            "{{\"cwd\":\"{}\",\"category\":\"ui\",\"trigger_paths\":[\"ui/src/\"],\"symptom\":\"漏写 size prop\",\"rule\":\"所有 Tabler 图标必须显式传 numeric size\"}}",
            repo_str.replace('\\', "\\\\")
        );
        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["lesson", "add", "--stdin"]),
            Some(&lesson_payload),
        );
        assert_eq!(code, 0, "stderr={err}");
        let added_les: Value = serde_json::from_str(&out).unwrap();
        let les_id = added_les["id"].as_str().unwrap().to_owned();

        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["handoff", "build", "--cwd", &repo_str, "--format", "md", "--write"]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        assert!(out.contains("# Helm 无损交接包"));
        assert!(out.contains("所有 Tabler 图标必须显式传 numeric size"));
        assert!(repo.join(".helm").join("latest-handoff.md").is_file());

        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["context", "inspect", "--cwd", &repo_str]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        let ctx_val: Value = serde_json::from_str(&out).unwrap();
        assert!(ctx_val["summary"]["hours"].as_u64().unwrap() >= 1);

        let (code, _, err) = run_cli_args(&usage, &vec_s(&["lesson", "delete", "--id", &les_id]), None);
        assert_eq!(code, 0, "stderr={err}");

        // 4d. workspace resolve bare `--done` boolean flag marks step completed
        let plan_payload = format!(
            "{{\"cwd\":\"{}\",\"id\":\"cli-plan-1\",\"target_page\":\"projects.board\",\"kind\":\"plan\",\"title\":\"验证布尔开关\",\"plan\":{{\"goal\":\"测试\",\"steps\":[{{\"id\":\"s1\",\"title\":\"步骤一\",\"done\":false}}]}}}}",
            repo_str.replace('\\', "\\\\")
        );
        let (code, _, err) = run_cli_args(&usage, &vec_s(&["workspace", "upsert", "--stdin"]), Some(&plan_payload));
        assert_eq!(code, 0, "stderr={err}");
        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["workspace", "resolve", "--cwd", &repo_str, "--id", "cli-plan-1", "--step", "s1", "--done"]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        let resolved_plan: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(resolved_plan["plan"]["steps"][0]["done"], true);

        // 4e. Phase 2 visual-gate set/status and compare open/list
        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["visual-gate", "set", "--cwd", &repo_str, "--mode", "blocking"]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["policy"]["mode"], "blocking");

        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&[
                "compare", "open", "--cwd", &repo_str, "--title", "CLI 对比会话",
                "--before-url", "http://127.0.0.1:4173", "--after-url", "http://127.0.0.1:5173",
                "--rate", "0.25",
            ]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["playbackRate"], 0.25);

        // 4f. Phase 3 perf record/list & non-loopback probe rejection
        let perf_payload = format!(
            "{{\"cwd\":\"{}\",\"groupKey\":\"cli-orders\",\"title\":\"CLI 性能实测\",\"phase\":\"before\",\"backend\":{{\"sampleCount\":10,\"p50Ms\":50.0,\"p95Ms\":90.0}}}}",
            repo_str.replace('\\', "\\\\")
        );
        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["perf", "record", "--stdin"]),
            Some(&perf_payload),
        );
        assert_eq!(code, 0, "stderr={err}");
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["run"]["groupKey"], "cli-orders");

        let (code, out, err) = run_cli_args(
            &usage,
            &vec_s(&["perf", "list", "--cwd", &repo_str]),
            None,
        );
        assert_eq!(code, 0, "stderr={err}");
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["evidenceCards"].as_array().unwrap().len(), 1);

        let (code, _, _) = run_cli_args(
            &usage,
            &vec_s(&["perf", "probe", "--cwd", &repo_str, "--url", "https://example.com"]),
            None,
        );
        assert_ne!(code, 0);

        // 5. unknown group fails cleanly with non-zero exit code on stderr
        let (code, out, err) = run_cli_args(&usage, &vec_s(&["nonexistent"]), None);
        assert_ne!(code, 0);
        assert!(out.is_empty());
        assert!(err.contains("CLI_UNKNOWN_GROUP"));
    }
}
