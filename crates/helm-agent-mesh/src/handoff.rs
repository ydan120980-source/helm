//! High-signal, lossless cross-Agent Handoff Bundle builder (`HandoffBundle`).
//!
//! Aggregates authoritative Helm project state (contract, decisions/consensus, plans/findings,
//! live worktree diff, matched project lessons, and an optional compact <=1500-char source
//! session takeaway) into a tight, redacted Markdown + JSON handoff package without dumping
//! bloated raw chat transcripts.

use crate::lessons::LessonEntry;
use crate::models::now_iso;
use crate::store_io::write_bytes_atomic;
use crate::workspace_bus::{WorkspaceItem, WorkspaceItemKind, WorkspaceItemStatus};
use helm_governance::TaskContract;
use project_workspace::display_path;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

pub const MAX_SESSION_EXCERPT_CHARS: usize = 1500;
const MAX_DIRTY_FILES_IN_HANDOFF: usize = 30;
const MAX_LESSONS_IN_HANDOFF: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffSections {
    #[serde(default = "default_true")]
    pub include_contract: bool,
    #[serde(default = "default_true")]
    pub include_decisions: bool,
    #[serde(default = "default_true")]
    pub include_plans_and_findings: bool,
    #[serde(default = "default_true")]
    pub include_worktree_diff: bool,
    #[serde(default = "default_true")]
    pub include_lessons: bool,
    #[serde(default = "default_true")]
    pub include_session_summary: bool,
}

fn default_true() -> bool {
    true
}

impl Default for HandoffSections {
    fn default() -> Self {
        Self {
            include_contract: true,
            include_decisions: true,
            include_plans_and_findings: true,
            include_worktree_diff: true,
            include_lessons: true,
            include_session_summary: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffSessionExcerpt {
    pub session_key: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub recent_user_intents: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_assistant_conclusion: Option<String>,
    /// Compact pre-formatted text strictly capped to `MAX_SESSION_EXCERPT_CHARS`.
    #[serde(default)]
    pub compact_text: String,
}

#[derive(Debug, Clone)]
pub struct HandoffBuildInput {
    pub project_id: String,
    pub project_name: String,
    pub project_root: String,
    pub worktree_id: String,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub dirty_files: Vec<(String, String)>,
    pub contract: Option<TaskContract>,
    pub workspace_items: Vec<WorkspaceItem>,
    pub lessons: Vec<LessonEntry>,
    pub session_excerpt: Option<HandoffSessionExcerpt>,
    pub target_agent: Option<String>,
    pub sections: HandoffSections,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffBundle {
    pub project_id: String,
    pub project_name: String,
    pub project_root: String,
    pub worktree_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_agent: Option<String>,
    pub generated_at: String,
    pub sections: HandoffSections,
    pub counts: HandoffCounts,
    pub char_count: usize,
    pub estimated_tokens: usize,
    pub markdown: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffCounts {
    pub has_contract: bool,
    pub decisions: usize,
    pub pending_decisions: usize,
    pub plans_and_todos: usize,
    pub open_findings: usize,
    pub consensus_rules: usize,
    pub dirty_files: usize,
    pub lessons: usize,
    pub has_session_summary: bool,
}

/// Zero-dependency secret redactor to guarantee handoff bundles never echo API keys or tokens.
pub fn redact_secrets(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        let mut redacted_line = line.to_owned();
        for prefix in [
            "sk-ant-",
            "sk-proj-",
            "sk-",
            "ghp_",
            "gho_",
            "github_pat_",
            "AIzaSy",
            "xoxb-",
            "xoxp-",
        ] {
            let mut search_from = 0usize;
            while search_from < redacted_line.len() {
                let Some(rel) = redacted_line[search_from..].find(prefix) else {
                    break;
                };
                let start = search_from + rel;
                // Avoid matching inside ordinary words such as `task-1`, `disk-0`, `mask-a`.
                let prev_is_word = start > 0
                    && redacted_line.as_bytes()[start - 1].is_ascii_alphanumeric();
                if prev_is_word {
                    search_from = start + prefix.len();
                    continue;
                }
                let rest = &redacted_line[start + prefix.len()..];
                let token_len = rest
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-' | b'.'))
                    .count();
                if token_len < 10 {
                    search_from = start + prefix.len() + token_len;
                    continue;
                }
                let end = start + prefix.len() + token_len;
                let replacement = "[REDACTED_TOKEN]";
                redacted_line.replace_range(start..end, replacement);
                search_from = start + replacement.len();
            }
        }
        // Redact every `Bearer <token>` occurrence on the same line
        let mut bearer_from = 0usize;
        while bearer_from < redacted_line.len() {
            let lower = redacted_line[bearer_from..].to_ascii_lowercase();
            let Some(rel) = lower.find("bearer ") else {
                break;
            };
            let pos = bearer_from + rel;
            let after = pos + 7;
            let token_len = redacted_line[after..]
                .bytes()
                .take_while(|b| !b.is_ascii_whitespace() && *b != b'"' && *b != b'\'')
                .count();
            if token_len >= 12 {
                let replacement = "[REDACTED_BEARER]";
                redacted_line.replace_range(after..after + token_len, replacement);
                bearer_from = after + replacement.len();
            } else {
                bearer_from = after + token_len;
            }
        }
        out.push_str(&redacted_line);
    }
    out
}

fn clamp_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub fn build_handoff_bundle(input: HandoffBuildInput) -> HandoffBundle {
    let mut md = String::with_capacity(4096);
    let mut counts = HandoffCounts::default();

    md.push_str(&format!("# Helm 无损交接包 · {}\n\n", input.project_name));
    md.push_str(&format!("- **项目路径**：`{}`\n", input.project_root));
    md.push_str(&format!(
        "- **工作树 / 分支**：`{}` / `{}`",
        input.worktree_id,
        input.branch.as_deref().unwrap_or("detached")
    ));
    if let Some(sha) = input.head_sha.as_deref() {
        let short: String = sha.chars().take(8).collect();
        md.push_str(&format!(" (`{short}`)"));
    }
    md.push('\n');
    if let Some(target) = input.target_agent.as_deref().filter(|s| !s.trim().is_empty()) {
        md.push_str(&format!("- **目标接手 Agent**：`{}`\n", target.trim()));
    }
    md.push('\n');

    // 1. Task Contract
    if input.sections.include_contract {
        if let Some(c) = &input.contract {
            counts.has_contract = true;
            md.push_str("## 1. 任务契约与边界\n");
            md.push_str(&format!("- **目标**：{}\n", redact_secrets(&c.goal)));
            if !c.allowed_paths.is_empty() {
                md.push_str(&format!(
                    "- **允许修改路径**：{}\n",
                    c.allowed_paths
                        .iter()
                        .map(|p| format!("`{p}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !c.forbidden_paths.is_empty() {
                md.push_str(&format!(
                    "- **禁止修改路径**：{}\n",
                    c.forbidden_paths
                        .iter()
                        .map(|p| format!("`{p}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !c.acceptance.is_empty() {
                let done = c.acceptance.iter().filter(|a| a.checked).count();
                md.push_str(&format!("- **验收项进度**（{done}/{}）：\n", c.acceptance.len()));
                for a in &c.acceptance {
                    let mark = if a.checked { "x" } else { " " };
                    md.push_str(&format!("  - [{mark}] {}\n", redact_secrets(&a.text)));
                }
            }
            md.push('\n');
        }
    }

    // 2. Decisions & Style Consensus
    if input.sections.include_decisions {
        let decisions: Vec<&WorkspaceItem> = input
            .workspace_items
            .iter()
            .filter(|i| i.kind == WorkspaceItemKind::Decision && i.status != WorkspaceItemStatus::Archived)
            .collect();
        let consensus: Vec<&WorkspaceItem> = input
            .workspace_items
            .iter()
            .filter(|i| i.kind == WorkspaceItemKind::Consensus && !i.status.is_closed())
            .collect();
        counts.decisions = decisions.len();
        counts.pending_decisions = decisions
            .iter()
            .filter(|d| d.status == WorkspaceItemStatus::PendingHuman)
            .count();
        counts.consensus_rules = consensus.len();

        if !decisions.is_empty() || !consensus.is_empty() {
            md.push_str("## 2. 决策与风格共识\n");
            for d in decisions.iter().take(10) {
                let st = match d.status {
                    WorkspaceItemStatus::PendingHuman => "待拍板",
                    WorkspaceItemStatus::Approved => "已拍板",
                    WorkspaceItemStatus::Deferred => "已暂缓",
                    WorkspaceItemStatus::Rejected => "已驳回",
                    _ => "已处理",
                };
                md.push_str(&format!("- **[决策·{st}] {}**", redact_secrets(&d.title)));
                if let Some(dp) = &d.decision {
                    if let Some(chosen) = &dp.chosen_option_id {
                        let label = dp
                            .options
                            .iter()
                            .find(|o| o.id == *chosen)
                            .map(|o| o.label.as_str())
                            .unwrap_or(chosen.as_str());
                        md.push_str(&format!(" → 选用：`{}`", redact_secrets(label)));
                    }
                    if let Some(note) = dp.user_note.as_deref().filter(|s| !s.trim().is_empty()) {
                        md.push_str(&format!("（批注：{}）", redact_secrets(note)));
                    }
                }
                md.push('\n');
            }
            for c in consensus.iter().take(6) {
                md.push_str(&format!("- **[共识] {}**\n", redact_secrets(&c.title)));
                if let Some(cp) = &c.consensus {
                    for r in cp.rules.iter().take(6) {
                        md.push_str(&format!("  - {}\n", redact_secrets(r)));
                    }
                }
            }
            md.push('\n');
        }
    }

    // 3. Active Plans, Todos & Open Findings
    if input.sections.include_plans_and_findings {
        let plans_todos: Vec<&WorkspaceItem> = input
            .workspace_items
            .iter()
            .filter(|i| {
                matches!(i.kind, WorkspaceItemKind::Plan | WorkspaceItemKind::Todo)
                    && !i.status.is_closed()
            })
            .collect();
        let findings: Vec<&WorkspaceItem> = input
            .workspace_items
            .iter()
            .filter(|i| i.kind == WorkspaceItemKind::Finding && !i.status.is_closed())
            .collect();
        counts.plans_and_todos = plans_todos.len();
        counts.open_findings = findings.len();

        if !plans_todos.is_empty() || !findings.is_empty() {
            md.push_str("## 3. 进行中计划、待办与未闭合发现\n");
            for p in plans_todos.iter().take(6) {
                md.push_str(&format!("- **[{}] {}**\n", p.kind.label(), redact_secrets(&p.title)));
                if let Some(plan) = &p.plan {
                    for s in plan.steps.iter().take(12) {
                        let mark = if s.done { "x" } else { " " };
                        md.push_str(&format!("  - [{mark}] {}\n", redact_secrets(&s.title)));
                    }
                }
                if let Some(todo) = &p.todo {
                    for c in todo.checklist.iter().take(10) {
                        let mark = if c.done { "x" } else { " " };
                        md.push_str(&format!("  - [{mark}] {}\n", redact_secrets(&c.text)));
                    }
                }
            }
            for f in findings.iter().take(10) {
                md.push_str(&format!(
                    "- **[发现·{:?}] {}**",
                    f.priority,
                    redact_secrets(&f.title)
                ));
                if let Some(fp) = &f.finding {
                    if let Some(file) = &fp.file {
                        md.push_str(&format!(" (`{file}`"));
                        if let Some(line) = fp.line {
                            md.push_str(&format!(":{line}"));
                        }
                        md.push(')');
                    }
                    if let Some(fix) = &fp.suggested_fix {
                        md.push_str(&format!(" — {}", redact_secrets(fix)));
                    }
                }
                md.push('\n');
            }
            md.push('\n');
        }
    }

    // 4. Worktree Live Diff Summary
    if input.sections.include_worktree_diff {
        counts.dirty_files = input.dirty_files.len();
        md.push_str("## 4. 当前工作树实时改动\n");
        if input.dirty_files.is_empty() {
            md.push_str("- 工作区干净，暂无未提交改动。\n\n");
        } else {
            md.push_str(&format!("- 共 {} 个未提交改动文件：\n", input.dirty_files.len()));
            for (path, status) in input.dirty_files.iter().take(MAX_DIRTY_FILES_IN_HANDOFF) {
                md.push_str(&format!("  - `[{status}]` `{path}`\n"));
            }
            if input.dirty_files.len() > MAX_DIRTY_FILES_IN_HANDOFF {
                md.push_str(&format!(
                    "  - …其余 {} 个文件已省略\n",
                    input.dirty_files.len() - MAX_DIRTY_FILES_IN_HANDOFF
                ));
            }
            md.push('\n');
        }
    }

    // 5. Project Lessons / Pitfalls
    if input.sections.include_lessons && !input.lessons.is_empty() {
        let taken: Vec<&LessonEntry> = input.lessons.iter().take(MAX_LESSONS_IN_HANDOFF).collect();
        counts.lessons = taken.len();
        md.push_str("## 5. 项目防踩坑红线（错题本）\n");
        for l in taken {
            md.push_str(&format!(
                "- **[{}]** {} → **必须遵守**：{}\n",
                l.category.label(),
                redact_secrets(&l.symptom),
                redact_secrets(&l.rule)
            ));
        }
        md.push('\n');
    }

    // 6. Optional Compact Source Session Summary (hard-capped <= 1500 chars)
    if input.sections.include_session_summary {
        if let Some(ex) = &input.session_excerpt {
            let mut body = String::new();
            if !ex.compact_text.trim().is_empty() {
                body.push_str(ex.compact_text.trim());
            } else {
                if !ex.recent_user_intents.is_empty() {
                    body.push_str("最近用户意图：\n");
                    for intent in ex.recent_user_intents.iter().take(3) {
                        body.push_str(&format!("- {}\n", intent.trim()));
                    }
                }
                if let Some(conclusion) = ex
                    .latest_assistant_conclusion
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    body.push_str(&format!("最新结论：{conclusion}\n"));
                }
            }
            let safe_body = clamp_chars(&redact_secrets(body.trim()), MAX_SESSION_EXCERPT_CHARS);
            if !safe_body.is_empty() {
                counts.has_session_summary = true;
                md.push_str(&format!(
                    "## 6. 源会话精简摘要（{} · 严格 <= {} 字）\n{}\n\n",
                    ex.agent, MAX_SESSION_EXCERPT_CHARS, safe_body
                ));
            }
        }
    }

    md.push_str("---\n> 接手后可直接运行 `helm --cli status` 或调用 Helm MCP 工具读取最新状态与验收项，无需重复探索全仓。\n");

    let char_count = md.chars().count();
    let estimated_tokens = ((char_count as f64) / 2.2).ceil() as usize;

    HandoffBundle {
        project_id: input.project_id,
        project_name: input.project_name,
        project_root: input.project_root,
        worktree_id: input.worktree_id,
        branch: input.branch,
        head_sha: input.head_sha,
        target_agent: input.target_agent,
        generated_at: now_iso(),
        sections: input.sections,
        counts,
        char_count,
        estimated_tokens,
        markdown: md,
        written_path: None,
    }
}

/// Explicitly writes `<project>/.helm/latest-handoff.md` when user or CLI requests `--write`.
/// Refuses symlinks on `.helm` or the target file.
pub fn write_handoff_to_project(project_root: &Path, markdown: &str) -> Result<String, String> {
    if !project_root.is_dir() {
        return Err("HANDOFF_PROJECT_ROOT_INVALID".to_owned());
    }
    let helm_dir = project_root.join(".helm");
    let target = helm_dir.join("latest-handoff.md");
    for candidate in [&helm_dir, &target] {
        if let Ok(meta) = fs::symlink_metadata(candidate) {
            if meta.file_type().is_symlink() {
                return Err("HANDOFF_SYMLINK_REJECTED".to_owned());
            }
        }
    }
    let safe_md = redact_secrets(markdown);
    write_bytes_atomic(&target, safe_md.as_bytes())?;
    Ok(display_path(&target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lessons::{LessonCategory, LessonScope};
    use tempfile::tempdir;

    #[test]
    fn handoff_bundle_caps_session_excerpt_redacts_secrets_and_writes_atomically() {
        let huge = "这是一个很长的历史结论包含密钥 sk-proj-abcdefghijklmnopqrstuvwxyz123456 ".repeat(80);
        let bundle = build_handoff_bundle(HandoffBuildInput {
            project_id: "proj-1".to_owned(),
            project_name: "helm".to_owned(),
            project_root: "E:/repo/helm".to_owned(),
            worktree_id: "main".to_owned(),
            branch: Some("main".to_owned()),
            head_sha: Some("abcdef1234567890".to_owned()),
            dirty_files: vec![("src-tauri/src/cli.rs".to_owned(), "M".to_owned())],
            contract: None,
            workspace_items: Vec::new(),
            lessons: vec![LessonEntry {
                id: "les-1".to_owned(),
                scope: LessonScope::Project,
                project_id: Some("proj-1".to_owned()),
                category: LessonCategory::Ui,
                trigger_paths: vec!["ui/".to_owned()],
                symptom: "硬编码颜色".to_owned(),
                rule: "始终使用 tokens.css 变量".to_owned(),
                source_agent: None,
                source_session: None,
                hit_count: 1,
                created_at: now_iso(),
                updated_at: now_iso(),
            }],
            session_excerpt: Some(HandoffSessionExcerpt {
                session_key: "claude:s1".to_owned(),
                agent: "claude".to_owned(),
                title: Some("P1 Dev".to_owned()),
                recent_user_intents: vec!["完成一期交接包".to_owned()],
                latest_assistant_conclusion: Some(huge),
                compact_text: String::new(),
            }),
            target_agent: Some("codex".to_owned()),
            sections: HandoffSections::default(),
        });

        assert!(bundle.markdown.contains("[REDACTED_TOKEN]"));
        assert!(!bundle.markdown.contains("sk-proj-abcdefghijklmnopqrstuvwxyz"));
        assert!(bundle.markdown.contains("项目防踩坑红线"));
        assert_eq!(bundle.counts.lessons, 1);
        assert!(bundle.counts.has_session_summary);
        // The excerpt section itself is strictly capped to <=1500 chars.
        let sec6 = bundle.markdown.split("## 6.").nth(1).unwrap();
        assert!(sec6.chars().count() <= MAX_SESSION_EXCERPT_CHARS + 200);

        let tmp = tempdir().unwrap();
        let written = write_handoff_to_project(tmp.path(), &bundle.markdown).unwrap();
        assert!(written.replace('\\', "/").ends_with("/.helm/latest-handoff.md"));
        assert!(tmp.path().join(".helm").join("latest-handoff.md").is_file());
    }

    #[test]
    fn redact_secrets_survives_ordinary_words_and_multiple_bearer_tokens_on_same_line() {
        let line = "Fix task-1 and disk-0 with sk-1234567890abcdef plus Bearer abcdef1234567890 and Bearer zyxwvu0987654321";
        let out = redact_secrets(line);
        assert!(out.contains("task-1"));
        assert!(out.contains("disk-0"));
        assert!(!out.contains("sk-1234567890abcdef"));
        assert!(!out.contains("abcdef1234567890"));
        assert!(!out.contains("zyxwvu0987654321"));
        assert_eq!(out.matches("[REDACTED_BEARER]").count(), 2);
        assert_eq!(out.matches("[REDACTED_TOKEN]").count(), 1);
    }
}
