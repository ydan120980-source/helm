//! Fast (<20ms) headless runtime hook handler (`helm.exe --hook <event>`).
//!
//! Supports all verified multi-agent hook protocols:
//! - Claude Code / Codex / Qoder: `pre-tool-use` (exit 2 + stderr hard block) & `stop`
//! - Gemini CLI: `before-tool` (stdout JSON `{"decision":"deny"|"allow"}` + exit 2 on block) & `after-agent`
//! - Cursor: `after-file-edit` (post-edit protected-path audit & activity alert) & `stop`

use helm_agent_mesh::record_activity;
use helm_governance::{
    evaluate_violations_with_approvals, load_approvals, load_contract, load_policy_effective,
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

pub fn evaluate_pre_tool_use(usage_dir: &Path, payload: &Value) -> Result<(), String> {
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
    let cwd = payload
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    if !cwd.is_dir() {
        return Ok(());
    }
    let (_, common) = git_common_dir_fast(&cwd);
    let key = common
        .map(|c| format!("git:{}", normalize_path(Path::new(&c))))
        .unwrap_or_else(|| format!("dir:{}", normalize_path(&cwd)));
    let project_id = project_id_for_key(&key);
    let worktree_id = worktree_id_for_path(&project_id, &cwd);

    let policy = load_policy_effective(usage_dir, &project_id, &cwd);
    let contract = load_contract(usage_dir, &project_id, &worktree_id);
    let approvals = load_approvals(usage_dir, &project_id);

    let planned: Vec<(String, String)> = targets
        .iter()
        .map(|raw| (relative_to_worktree(&cwd, raw), "planned".to_owned()))
        .collect();
    let eval = evaluate_violations_with_approvals(
        &cwd,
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

    match event.as_str() {
        "pre-tool-use" | "pre_tool_use" => match evaluate_pre_tool_use(&usage_dir, &payload) {
            Ok(()) => Some(ExitCode::SUCCESS),
            Err(msg) => {
                eprintln!("{msg}");
                // Exit code 2 signals hard block with stderr feedback to Claude Code / Codex / Qoder.
                Some(ExitCode::from(2))
            }
        },
        "before-tool" | "before_tool" => match evaluate_pre_tool_use(&usage_dir, &payload) {
            Ok(()) => {
                println!("{}", json!({ "decision": "allow" }));
                Some(ExitCode::SUCCESS)
            }
            Err(msg) => {
                println!(
                    "{}",
                    json!({
                        "decision": "deny",
                        "reason": msg,
                        "systemMessage": msg
                    })
                );
                eprintln!("{msg}");
                Some(ExitCode::from(2))
            }
        },
        "after-file-edit" | "after_file_edit" => {
            if let Err(msg) = evaluate_pre_tool_use(&usage_dir, &payload) {
                eprintln!("{msg}");
            }
            println!("{{}}");
            Some(ExitCode::SUCCESS)
        }
        "stop" | "after-agent" | "after_agent" => {
            let agent = payload.get("agent").and_then(Value::as_str).unwrap_or("agent");
            record_activity(
                &usage_dir,
                "hook",
                agent,
                "agent_stop",
                "外部 Agent 结束一轮执行，已提醒 Helm 刷新状态",
                None,
                None,
                Some("neutral"),
            );
            Some(ExitCode::SUCCESS)
        }
        _ => Some(ExitCode::SUCCESS),
    }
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
}
