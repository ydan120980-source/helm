//! Secondary lightweight Agent dispatch & MCP short-handoff builder.
//!
//! Primary integration flows through Helm's built-in native MCP Server (`helm.exe --mcp-server`).
//! This module provides compact MCP handoff directives (replacing multi-KB clipboard dumps)
//! plus optional secondary helpers to launch an interactive terminal with context.

use crate::models::ReviewSession;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpDirective {
    pub title: String,
    pub short_prompt: String,
    pub session_id: Option<String>,
    pub playbook_uri: String,
}

/// Builds a concise 4-line MCP directive that instructs any MCP-connected Agent
/// (Antigravity, Claude Code, Codex, OpenCode, Cursor, etc.) to pull full context,
/// playbooks, and probes directly from Helm MCP and write structured results back.
pub fn build_review_mcp_directive(session: &ReviewSession) -> McpDirective {
    let playbook_uri = format!("helm://playbooks/{}", session.playbook_id);
    let extra_visual = if matches!(session.profile, crate::models::ReviewProfile::Frontend) {
        "\n- 同时读取 `helm://visual/apple-motion-rubric` 与 `helm://visual/dom-audit.js` 在真实浏览器做多视口、深浅色与悬停态验收。"
    } else {
        ""
    };
    let short_prompt = format!(
        "请通过已连接的 Helm MCP 对当前工作区执行「{}」（会话 `{}`，第 {}/{} 轮）：\n\
         - 先调用 `helm_get_project_context` 与读取 `{}` 获取任务边界、规范与检查结果；{}\n\
         - 按独立只读审查铁律审计，完成后调用 `helm_review_submit_ledger(project_id=\"{}\", session_id=\"{}\", ...)` 把结构化缺陷、量化指标与截图路径回传到 Helm 代码检查；\n\
         - 若全部阻塞项已闭环，调用 `helm_review_signoff` 签发 GO / CONDITIONAL GO / NO-GO。",
        session.title,
        session.session_id,
        session.current_round,
        session.max_rounds,
        playbook_uri,
        extra_visual,
        session.project_id,
        session.session_id,
    );
    McpDirective {
        title: format!("MCP 协同指令 · {}", session.title),
        short_prompt,
        session_id: Some(session.session_id.clone()),
        playbook_uri,
    }
}

pub fn build_cleanup_mcp_directive(project_id: &str, project_name: &str) -> McpDirective {
    let short_prompt = format!(
        "请通过 Helm MCP 对项目「{project_name}」（`{project_id}`）执行 Vibe Coding 健康体检与过期产物清理：\n\
         - 调用 `helm_scan_stale_artifacts(project_id=\"{project_id}\")` 盘点可安全释放的编译与缓存产物；\n\
         - 先用 `helm_clean_stale_artifacts(dry_run=true)` 列出清单向我确认，绝不触碰源码与占用中目录；\n\
         - 同步调用 `helm_run_checks(project_id=\"{project_id}\", tier=\"quick\")` 汇报代码质量摘要。"
    );
    McpDirective {
        title: format!("MCP 清理与体检指令 · {project_name}"),
        short_prompt,
        session_id: None,
        playbook_uri: "helm://playbooks/vibe-hygiene-cleanup".to_owned(),
    }
}

/// Optional secondary helper: opens a Windows Terminal or PowerShell window at `worktree_dir`
/// ready to invoke the chosen Agent CLI (`claude` / `codex` / `opencode` / `gemini`),
/// without any unsafe shell string interpolation of user text.
pub fn open_agent_terminal(
    worktree_dir: &Path,
    agent_id: &str,
    resume_session_id: Option<&str>,
) -> Result<String, String> {
    if !worktree_dir.is_dir() {
        return Err("WORKTREE_DIR_NOT_FOUND".to_owned());
    }
    let safe_resume = resume_session_id
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        });

    let launch_cmd: Option<Vec<&str>> = match agent_id {
        "claude" => Some(match safe_resume {
            Some(id) => vec!["claude", "--resume", id],
            None => vec!["claude"],
        }),
        "codex" => Some(match safe_resume {
            Some(id) => vec!["codex", "resume", id],
            None => vec!["codex"],
        }),
        "opencode" => Some(match safe_resume {
            Some(id) => vec!["opencode", "-s", id],
            None => vec!["opencode"],
        }),
        "gemini" => Some(match safe_resume {
            Some(id) => vec!["gemini", "--resume", id],
            None => vec!["gemini"],
        }),
        "qoder" => Some(vec!["qodercli"]),
        "qwen" => Some(vec!["qwen"]),
        _ => None,
    };

    #[cfg(windows)]
    {
        use std::process::Command;
        let wt = helm_governance::find_executable(&["wt.exe"], &[]);
        if let Some(wt_exe) = wt {
            let mut cmd = Command::new(wt_exe);
            cmd.arg("-d").arg(worktree_dir);
            if let Some(parts) = &launch_cmd {
                cmd.arg("cmd").arg("/K");
                for p in parts {
                    cmd.arg(p);
                }
            }
            cmd.spawn().map_err(|_| "TERMINAL_LAUNCH_FAILED".to_owned())?;
            return Ok(format!(
                "已在 Windows Terminal 打开 {}",
                launch_cmd.map(|p| p.join(" ")).unwrap_or_else(|| "工作目录".to_owned())
            ));
        }
        let mut cmd = Command::new("cmd.exe");
        cmd.arg("/C")
            .arg("start")
            .arg("")
            .arg("/D")
            .arg(worktree_dir)
            .arg("cmd.exe")
            .arg("/K");
        if let Some(parts) = &launch_cmd {
            for p in parts {
                cmd.arg(p);
            }
        }
        cmd.spawn().map_err(|_| "TERMINAL_LAUNCH_FAILED".to_owned())?;
        Ok("已在终端打开工作目录".to_owned())
    }
    #[cfg(not(windows))]
    {
        let _ = (worktree_dir, launch_cmd);
        Err("TERMINAL_LAUNCH_UNSUPPORTED".to_owned())
    }
}
