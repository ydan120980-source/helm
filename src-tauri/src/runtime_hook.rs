//! Fast (<20ms) headless runtime hook handler (`helm.exe --hook <event>`).
//!
//! Supports all verified multi-agent hook protocols:
//! - Claude Code / Codex / Qoder: `pre-tool-use` (exit 2 + stderr hard block) & `stop`
//! - Gemini CLI: `before-tool` (stdout JSON `{"decision":"deny"|"allow"}` + exit 2 on block) & `after-agent`
//! - Cursor: `after-file-edit` (post-edit protected-path audit & activity alert) & `stop`

use helm_agent_mesh::{
    add_lesson, format_hook_alert_banner, record_activity, upsert_workspace_item, AddLessonInput,
    FindingPayload, LessonCategory, LessonScope, SurfacePageId, SurfaceSlot, UpsertWorkspaceInput,
    WorkspaceItemKind, WorkspaceItemStatus, WorkspacePriority,
};
use helm_governance::{
    collect_worktree_changes, evaluate_violations_with_approvals, load_approvals, load_contract,
    load_policy_effective, load_visual_gate_policy, scan_changed_frontend_redlines_with_policy,
    DiagnosticSeverity, VisualGateMode,
};
use project_workspace::{git_common_dir_fast, normalize_path, project_id_for_key, worktree_id_for_path};
use serde_json::{json, Value};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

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

fn extract_patch_targets(patch: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in patch.lines() {
        let trimmed = line.trim();
        for prefix in [
            "*** Update File:",
            "*** Add File:",
            "*** Delete File:",
            "*** Move to:",
        ] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                let p = rest.trim();
                if !p.is_empty() {
                    out.push(p.to_owned());
                }
            }
        }
    }
    out
}

fn extract_target_paths(payload: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for ptr in [
        "/tool_input/file_path",
        "/tool_input/path",
        "/tool_input/target_file",
        "/tool_input/TargetFile",
        "/file_path",
        "/path",
    ] {
        if let Some(s) = payload.pointer(ptr).and_then(Value::as_str).map(str::trim) {
            if !s.is_empty() && !out.iter().any(|existing| existing == s) {
                out.push(s.to_owned());
            }
        }
    }
    // Codex `apply_patch` payloads pass the patch body under tool_input.input / patch / command.
    for ptr in [
        "/tool_input/input",
        "/tool_input/patch",
        "/tool_input/diff",
        "/input",
    ] {
        if let Some(patch) = payload.pointer(ptr).and_then(Value::as_str) {
            for p in extract_patch_targets(patch) {
                if !out.iter().any(|existing| existing == &p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn relative_to_worktree(worktree: &Path, candidate: &str) -> String {
    let p = Path::new(candidate);
    if p.is_absolute() {
        let wt_norm = normalize_path(worktree);
        let p_norm = normalize_path(p);
        if let Some(rest) = p_norm.strip_prefix(&format!("{wt_norm}/")) {
            return rest.to_owned();
        }
    }
    candidate.replace('\\', "/").trim_start_matches("./").to_owned()
}

fn resolve_hook_cwd(payload: &Value) -> PathBuf {
    if let Some(s) = payload
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(s);
    }
    if let Some(s) = payload
        .get("workspace_roots")
        .or_else(|| payload.get("workspaceRoots"))
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return PathBuf::from(s);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn resolve_worktree_root(cwd: &Path) -> PathBuf {
    let mut cur = Some(cwd);
    while let Some(dir) = cur {
        if dir.join(".git").exists() {
            return dir.to_path_buf();
        }
        cur = dir.parent();
    }
    cwd.to_path_buf()
}

fn fnv1a_hex8(input: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08x}", (h ^ (h >> 32)) as u32)
}

fn is_cursor_payload(payload: &Value) -> bool {
    payload.get("cursor_version").is_some()
        || payload.get("workspace_roots").is_some()
        || payload
            .get("agent")
            .and_then(Value::as_str)
            .map(|a| a.eq_ignore_ascii_case("cursor"))
            .unwrap_or(false)
}

pub fn canonical_project_id_for_worktree(wt_root: &Path) -> String {
    let (_, common) = git_common_dir_fast(wt_root);
    let key = common
        .map(|c| format!("git:{}", normalize_path(Path::new(&c))))
        .unwrap_or_else(|| format!("dir:{}", normalize_path(wt_root)));
    project_id_for_key(&key)
}

fn evaluate_pre_tool_use(usage_dir: &Path, payload: &Value) -> Result<(), String> {
    let tool_name = payload
        .get("tool_name")
        .or_else(|| payload.get("toolName"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_write_tool = tool_name.is_empty()
        || matches!(
            tool_name.to_ascii_lowercase().as_str(),
            "edit"
                | "write"
                | "multiedit"
                | "edit_file"
                | "write_file"
                | "replace"
                | "filewrite"
                | "notebookedit"
                | "apply_patch"
        );
    if !is_write_tool {
        return Ok(());
    }
    let targets = extract_target_paths(payload);
    if targets.is_empty() {
        return Ok(());
    }
    let cwd = resolve_hook_cwd(payload);
    if !cwd.is_dir() {
        return Ok(());
    }
    let wt_root = resolve_worktree_root(&cwd);
    let project_id = canonical_project_id_for_worktree(&wt_root);
    let worktree_id = worktree_id_for_path(&project_id, &wt_root);

    let policy = load_policy_effective(usage_dir, &project_id, &wt_root);
    let contract = load_contract(usage_dir, &project_id, &worktree_id);
    let approvals = load_approvals(usage_dir, &project_id);

    let planned: Vec<(String, String)> = targets
        .iter()
        .map(|raw| (relative_to_worktree(&wt_root, raw), "planned".to_owned()))
        .collect();
    let eval = evaluate_violations_with_approvals(
        &wt_root,
        &worktree_id,
        &planned,
        &policy,
        contract.as_ref(),
        &approvals,
    );
    if let Some(v) = eval.active.first() {
        let msg = format!(
            "Helm 运行时护栏已拦截写入 `{}`（命中受保护文件或任务边界规则 {:?}）。请先在 Helm 代码检查确认边界或申请人工放行。",
            v.path, v.reason
        );
        record_activity(
            usage_dir,
            "hook",
            payload.get("agent").and_then(Value::as_str).unwrap_or("agent"),
            "pre_tool_use_blocked",
            &msg,
            Some(&project_id),
            None,
            Some("error"),
        );
        return Err(msg);
    }
    Ok(())
}

/// Evaluates the Phase 2 Visual Redline Hard Gate when an external Agent finishes a turn (`stop` / `after-agent`).
/// - In `advisory` mode (default): records a non-blocking activity note and returns `Ok(())`.
/// - In `blocking` mode with `stop_hook_enabled`: runs millisecond static redline scan on changed
///   frontend files; if blocking redlines hit, publishes structured Findings to the Workspace Bus,
///   optionally promotes them into Project Lessons Memory, and returns `Err(feedback)` to block turn exit.
pub fn evaluate_stop_visual_gate(usage_dir: &Path, payload: &Value) -> Result<(), String> {
    let agent = payload
        .get("agent")
        .and_then(Value::as_str)
        .unwrap_or("agent");
    let cwd = resolve_hook_cwd(payload);

    if !cwd.is_dir() {
        record_activity(
            usage_dir,
            "hook",
            agent,
            "agent_stop",
            "外部 Agent 结束一轮执行，已提醒 Helm 刷新状态",
            None,
            None,
            Some("neutral"),
        );
        return Ok(());
    }

    let wt_root = resolve_worktree_root(&cwd);
    let project_id = canonical_project_id_for_worktree(&wt_root);
    let worktree_id = worktree_id_for_path(&project_id, &wt_root);

    // Prevent infinite Stop-hook retry loops (e.g. Claude Code sets stop_hook_active=true on re-entry)
    if payload
        .get("stop_hook_active")
        .or_else(|| payload.get("stopHookActive"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        record_activity(
            usage_dir,
            "hook",
            agent,
            "visual_gate_loop_guard",
            "视觉红线硬门禁二次触发防循环放行，保留协同发现供人工核查",
            Some(&project_id),
            None,
            Some("warn"),
        );
        return Ok(());
    }

    let visual_policy = load_visual_gate_policy(usage_dir, &project_id);
    if visual_policy.mode != VisualGateMode::Blocking || !visual_policy.stop_hook_enabled {
        record_activity(
            usage_dir,
            "hook",
            agent,
            "agent_stop",
            "外部 Agent 结束一轮执行，已提醒 Helm 刷新状态",
            Some(&project_id),
            None,
            Some("neutral"),
        );
        return Ok(());
    }

    let changes = collect_worktree_changes(&wt_root, None);
    let (_scanned, diags) =
        scan_changed_frontend_redlines_with_policy(&wt_root, &changes, &visual_policy);
    let blocking: Vec<_> = diags
        .into_iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .collect();

    if blocking.is_empty() {
        record_activity(
            usage_dir,
            "hook",
            agent,
            "agent_stop",
            "回合结束视觉红线硬门禁通过（0 项阻断）",
            Some(&project_id),
            None,
            Some("ok"),
        );
        return Ok(());
    }

    let mut summary_lines = Vec::new();
    for (idx, d) in blocking.iter().take(6).enumerate() {
        let rule = d.rule_id.as_deref().unwrap_or("ui-redline");
        let file = d.file.as_deref().unwrap_or("<ui>");
        let line = d.line.unwrap_or(0);
        summary_lines.push(format!("{}. {file}:{line} [{rule}] {}", idx + 1, d.message));

        let lesson_cat = if rule.starts_with("motion-") {
            LessonCategory::Motion
        } else {
            LessonCategory::Ui
        };
        let promoted_id = if visual_policy.auto_record_lesson {
            add_lesson(
                usage_dir,
                AddLessonInput {
                    id: Some(format!("les-vgate-{rule}")),
                    scope: Some(LessonScope::Project),
                    project_id: Some(project_id.clone()),
                    category: Some(lesson_cat),
                    trigger_paths: vec![file.to_owned()],
                    symptom: format!("回合结束视觉门禁命中 `{rule}`（{file}:{line}）"),
                    rule: d.message.clone(),
                    source_agent: Some(agent.to_owned()),
                    source_session: None,
                },
            )
            .ok()
            .map(|l| l.id)
        } else {
            None
        };

        let finding_id = format!(
            "vgate-{}-{}-{}",
            rule.replace('_', "-"),
            fnv1a_hex8(file),
            line
        );
        let _ = upsert_workspace_item(
            usage_dir,
            UpsertWorkspaceInput {
                id: Some(finding_id),
                project_id: project_id.clone(),
                project_name: None,
                worktree_id: Some(worktree_id.clone()),
                target_page: Some(SurfacePageId::ProjectsBoard),
                slot: Some(SurfaceSlot::Main),
                kind: Some(WorkspaceItemKind::Finding),
                title: format!("视觉红线拦截：{file}:{line} [{rule}]"),
                summary: Some(d.message.clone()),
                status: Some(WorkspaceItemStatus::Active),
                priority: Some(WorkspacePriority::P1),
                source_agent: "visual-hard-gate".to_owned(),
                session_ref: None,
                tags: vec!["visual-hard-gate".to_owned(), rule.to_owned()],
                pinned: Some(false),
                order: None,
                finding: Some(FindingPayload {
                    category: Some(if rule.starts_with("motion-") { "motion" } else { "ui" }.to_owned()),
                    file: Some(file.to_owned()),
                    line: Some(line),
                    observed: Some(d.message.clone()),
                    expected: Some("请按 Helm 视觉与动效红线修复后重新结束本轮。".to_owned()),
                    suggested_fix: Some(d.message.clone()),
                    promoted_lesson_id: promoted_id,
                    ..Default::default()
                }),
                plan: None,
                decision: None,
                consensus: None,
                todo: None,
                blocks: Vec::new(),
            },
        );
    }

    let msg = format!(
        "Helm 视觉红线硬门禁已拦截本轮收尾（命中 {} 项阻断缺陷，已自动记入协同发现{}）：\n{}",
        blocking.len(),
        if visual_policy.auto_record_lesson { "与项目错题本" } else { "" },
        summary_lines.join("\n")
    );
    record_activity(
        usage_dir,
        "hook",
        agent,
        "visual_gate_blocked",
        &format!("视觉红线硬门禁拦截 {} 项低级 UI/动效缺陷", blocking.len()),
        Some(&project_id),
        None,
        Some("error"),
    );
    Err(msg)
}

/// Pure hook dispatcher returning `(exit_code, optional_stdout, optional_stderr)`
/// so protocol semantics across Claude Code / Codex / Qoder / Gemini CLI / Cursor are unit-tested.
pub fn dispatch_hook_event(
    usage_dir: &Path,
    event: &str,
    payload: &Value,
) -> (u8, Option<String>, Option<String>) {
    match event {
        "pre-tool-use" | "pre_tool_use" => match evaluate_pre_tool_use(usage_dir, payload) {
            Ok(()) => (0, None, None),
            Err(msg) => (2, None, Some(msg)),
        },
        "before-tool" | "before_tool" => match evaluate_pre_tool_use(usage_dir, payload) {
            Ok(()) => (0, Some(json!({ "decision": "allow" }).to_string()), None),
            Err(msg) => (
                2,
                Some(
                    json!({
                        "decision": "deny",
                        "reason": msg,
                        "systemMessage": msg
                    })
                    .to_string(),
                ),
                Some(msg),
            ),
        },
        "after-file-edit" | "after_file_edit" => {
            let err_out = evaluate_pre_tool_use(usage_dir, payload).err();
            (0, Some("{}".to_owned()), err_out)
        }
        "stop" => match evaluate_stop_visual_gate(usage_dir, payload) {
            Ok(()) => {
                let cwd = resolve_hook_cwd(payload);
                let wt = resolve_worktree_root(&cwd);
                let pid = canonical_project_id_for_worktree(&wt);
                let hot_note = format_hook_alert_banner(usage_dir, Some(&pid));
                let stdout = if is_cursor_payload(payload) {
                    Some("{}".to_owned())
                } else {
                    None
                };
                (0, stdout, hot_note)
            }
            Err(msg) => {
                if is_cursor_payload(payload) {
                    (
                        0,
                        Some(json!({ "followup_message": msg }).to_string()),
                        Some(msg),
                    )
                } else {
                    (2, None, Some(msg))
                }
            }
        },
        "after-agent" | "after_agent" => match evaluate_stop_visual_gate(usage_dir, payload) {
            Ok(()) => {
                let cwd = resolve_hook_cwd(payload);
                let wt = resolve_worktree_root(&cwd);
                let pid = canonical_project_id_for_worktree(&wt);
                let out = match format_hook_alert_banner(usage_dir, Some(&pid)) {
                    Some(note) => json!({ "decision": "allow", "systemMessage": note }).to_string(),
                    None => json!({ "decision": "allow" }).to_string(),
                };
                (0, Some(out), None)
            }
            Err(msg) => (
                2,
                Some(
                    json!({
                        "decision": "deny",
                        "reason": msg,
                        "systemMessage": msg
                    })
                    .to_string(),
                ),
                Some(msg),
            ),
        },
        _ => (0, None, None),
    }
}

pub fn maybe_run_from_args() -> Option<ExitCode> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.as_os_str() != "--hook" {
        return None;
    }
    let event = args.next()?.to_string_lossy().to_ascii_lowercase();
    let Some(usage_dir) = default_usage_dir() else {
        return Some(ExitCode::SUCCESS);
    };
    let mut raw = String::new();
    let _ = io::stdin().take(256 * 1024).read_to_string(&mut raw);
    let payload: Value = serde_json::from_str(&raw).unwrap_or_else(|_| Value::Null);

    let (code, stdout, stderr) = dispatch_hook_event(&usage_dir, &event, &payload);
    if let Some(out) = stdout {
        println!("{out}");
    }
    if let Some(err) = stderr {
        eprintln!("{err}");
    }
    Some(ExitCode::from(code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn pre_tool_use_blocks_protected_agents_md_and_allows_src_file() {
        let dir = tempdir().unwrap();
        let data = dir.path().join("usage");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&repo).unwrap();

        let blocked = evaluate_pre_tool_use(
            &data,
            &json!({
                "tool_name": "Edit",
                "cwd": repo.to_string_lossy(),
                "tool_input": { "file_path": repo.join("AGENTS.md").to_string_lossy() }
            }),
        );
        assert!(blocked.is_err());

        let allowed = evaluate_pre_tool_use(
            &data,
            &json!({
                "tool_name": "Edit",
                "cwd": repo.to_string_lossy(),
                "tool_input": { "file_path": repo.join("src/main.rs").to_string_lossy() }
            }),
        );
        assert!(allowed.is_ok());
    }

    #[test]
    fn codex_apply_patch_and_gemini_replace_block_protected_files() {
        let dir = tempdir().unwrap();
        let data = dir.path().join("usage");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&repo).unwrap();

        let codex_blocked = evaluate_pre_tool_use(
            &data,
            &json!({
                "tool_name": "apply_patch",
                "cwd": repo.to_string_lossy(),
                "tool_input": {
                    "input": "*** Begin Patch\n*** Update File: AGENTS.md\n@@\n-old\n+new\n*** End Patch"
                }
            }),
        );
        assert!(codex_blocked.is_err());

        let gemini_blocked = evaluate_pre_tool_use(
            &data,
            &json!({
                "tool_name": "replace",
                "cwd": repo.to_string_lossy(),
                "tool_input": { "path": "AGENTS.md" }
            }),
        );
        assert!(gemini_blocked.is_err());
    }

    #[test]
    fn stop_visual_hard_gate_blocks_low_level_ui_defect_and_records_finding_and_lesson() {
        use helm_agent_mesh::{load_lessons, load_workspace_items};
        use helm_governance::{save_visual_gate_policy, VisualGatePolicy};
        use std::process::Command;

        let dir = tempdir().unwrap();
        let data = dir.path().join("usage");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(repo.join("ui/src")).unwrap();

        let _ = Command::new("git").args(["init", "-b", "main"]).arg(&repo).output();
        std::fs::write(
            repo.join("ui/src/bad.css"),
            ".btn {\n  transition: all 0.2s;\n}\n",
        )
        .unwrap();

        let (_, common) = git_common_dir_fast(&repo);
        let key = common
            .map(|c| format!("git:{}", normalize_path(Path::new(&c))))
            .unwrap_or_else(|| format!("dir:{}", normalize_path(&repo)));
        let pid = project_id_for_key(&key);

        // Advisory mode allows exit
        assert!(evaluate_stop_visual_gate(
            &data,
            &json!({ "agent": "claude", "cwd": repo.to_string_lossy() })
        )
        .is_ok());

        // Blocking mode rejects with actionable diagnostics + Finding + Lesson
        save_visual_gate_policy(
            &data,
            &pid,
            VisualGatePolicy {
                mode: VisualGateMode::Blocking,
                stop_hook_enabled: true,
                auto_record_lesson: true,
                ..Default::default()
            },
        )
        .unwrap();

        let res = evaluate_stop_visual_gate(
            &data,
            &json!({ "agent": "claude", "cwd": repo.to_string_lossy() }),
        );
        assert!(res.is_err());
        let err = res.unwrap_err();
        assert!(err.contains("motion-no-transition-all"));
        assert!(!load_workspace_items(&data, &pid).is_empty());
        assert!(!load_lessons(&data, Some(&pid), None).is_empty());

        // Subdirectory cwd + second file on same line must also hit and produce distinct finding IDs
        std::fs::write(
            repo.join("ui/src/bad2.css"),
            ".btn2 {\n  transition: all 0.2s;\n}\n",
        )
        .unwrap();
        let sub_res = evaluate_stop_visual_gate(
            &data,
            &json!({ "agent": "cursor", "workspace_roots": [repo.join("ui").to_string_lossy()] }),
        );
        assert!(sub_res.is_err());
        let findings: Vec<_> = load_workspace_items(&data, &pid)
            .into_iter()
            .filter(|i| i.id.starts_with("vgate-motion-no-transition-all-"))
            .collect();
        assert!(findings.len() >= 2, "expected distinct finding IDs across files: {:?}", findings);

        // Protocol exit-code contract: Cursor stop returns exit 0 + stdout followup_message;
        // Claude Code stop returns exit 2 + stderr feedback.
        let (cursor_code, cursor_out, _) = dispatch_hook_event(
            &data,
            "stop",
            &json!({ "agent": "cursor", "workspace_roots": [repo.join("ui").to_string_lossy()] }),
        );
        assert_eq!(cursor_code, 0);
        assert!(cursor_out.as_deref().unwrap_or("").contains("followup_message"));

        let (claude_code, claude_out, claude_err) = dispatch_hook_event(
            &data,
            "stop",
            &json!({ "agent": "claude", "cwd": repo.to_string_lossy() }),
        );
        assert_eq!(claude_code, 2);
        assert!(claude_out.is_none());
        assert!(claude_err.as_deref().unwrap_or("").contains("motion-no-transition-all"));

        // stop_hook_active=true prevents infinite Stop retry loops
        assert!(evaluate_stop_visual_gate(
            &data,
            &json!({ "agent": "claude", "cwd": repo.to_string_lossy(), "stop_hook_active": true })
        )
        .is_ok());
    }

    #[test]
    fn stop_and_after_agent_hooks_surface_project_scoped_hot_alerts_with_canonical_pid() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("usage");
        let repo = tmp.path().join("my-app");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&repo).unwrap();

        let pid = canonical_project_id_for_worktree(&repo);
        helm_agent_mesh::record_health_signal(
            &data,
            helm_agent_mesh::HealthSignalInput {
                dedupe_key: format!("proj:fault:{pid}"),
                category: helm_agent_mesh::SignalCategory::GovernanceAlert,
                severity: helm_agent_mesh::SignalSeverity::P1,
                title: "项目级测试热警报".to_owned(),
                summary: "确认 Hook 能用规范 project_id 命中项目级热信号".to_owned(),
                source: "unit_test".to_owned(),
                project_id: Some(pid.clone()),
                suggested_action: None,
            },
        )
        .unwrap();

        let (code1, _out1, err1) = dispatch_hook_event(
            &data,
            "stop",
            &json!({ "agent": "claude", "cwd": repo.to_string_lossy() }),
        );
        assert_eq!(code1, 0);
        assert!(
            err1.as_deref().unwrap_or("").contains("项目级测试热警报"),
            "stop hook must surface project-scoped hot alert: {:?}",
            err1
        );

        let (code2, out2, _err2) = dispatch_hook_event(
            &data,
            "after-agent",
            &json!({ "agent": "gemini", "cwd": repo.to_string_lossy() }),
        );
        assert_eq!(code2, 0);
        assert!(
            out2.as_deref().unwrap_or("").contains("项目级测试热警报"),
            "after-agent hook must surface project-scoped hot alert: {:?}",
            out2
        );
    }
}
