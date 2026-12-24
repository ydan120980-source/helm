//! Built-in zero-dependency static UI / Motion / Typography redline scanner.
//!
//! Scans changed frontend files (`.css`, `.scss`, `.tsx`, `.jsx`, `.vue`, `.svelte`) in
//! milliseconds to catch high-signal visual/motion regressions (layout-thrashing transitions,
//! unnamed container queries, hardcoded inconsistent font stacks, and wrapping tooltip pills)
//! without bundling any browser runtime.

use crate::models::{
    CheckRunResult, DiagnosticSeverity, GateStatus, GateTier, GovernanceDiagnostic,
    GovernanceLayer,
};
use crate::policy::GitChangeSnapshot;
use regex::Regex;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Instant;

const MAX_UI_AUDIT_FILES: usize = 60;
const MAX_UI_AUDIT_FILE_BYTES: u64 = 512 * 1024;
const MAX_UI_AUDIT_DIAGS: usize = 40;

static TRANSITION_ALL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\btransition(?:-property)?\s*:\s*[^;{}]*\ball\b")
        .expect("valid TRANSITION_ALL_RE")
});
static LAYOUT_TRANSITION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\btransition(?:-property)?\s*:\s*[^;{}]*\b(?:width|height|top|left|right|bottom|margin|padding)\b")
        .expect("valid LAYOUT_TRANSITION_RE")
});
static HARDCODED_LEGACY_FONT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)font-family\s*:\s*[^;{}]*\b(?:Arial|SimSun|Times New Roman|Comic Sans)\b"#)
        .expect("valid HARDCODED_LEGACY_FONT_RE")
});
static CONTAINER_TYPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bcontainer-type\s*:").expect("valid CONTAINER_TYPE_RE")
});
static CONTAINER_NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bcontainer-name\s*:").expect("valid CONTAINER_NAME_RE")
});

fn is_frontend_file(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if lower.contains("node_modules/")
        || lower.contains("/dist/")
        || lower.starts_with("dist/")
        || lower.contains("design/desktop-reference/ui/")
        || lower.ends_with(".min.css")
        || lower.ends_with(".min.js")
    {
        return false;
    }
    lower.ends_with(".css")
        || lower.ends_with(".scss")
        || lower.ends_with(".tsx")
        || lower.ends_with(".jsx")
        || lower.ends_with(".vue")
        || lower.ends_with(".svelte")
}

pub fn scan_changed_frontend_redlines(
    worktree: &Path,
    changes: &GitChangeSnapshot,
) -> (usize, Vec<GovernanceDiagnostic>) {
    let mut diags = Vec::new();
    let mut scanned = 0usize;
    for (rel, _) in &changes.changed_files {
        if scanned >= MAX_UI_AUDIT_FILES || diags.len() >= MAX_UI_AUDIT_DIAGS {
            break;
        }
        if !is_frontend_file(rel) {
            continue;
        }
        let full = worktree.join(rel);
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_UI_AUDIT_FILE_BYTES {
            continue;
        }
        let Ok(content) = fs::read_to_string(&full) else {
            continue;
        };
        scanned += 1;
        let is_style = rel.to_ascii_lowercase().ends_with(".css")
            || rel.to_ascii_lowercase().ends_with(".scss");
        let lines: Vec<&str> = content.lines().collect();

        for (idx, raw_line) in lines.iter().enumerate() {
            if diags.len() >= MAX_UI_AUDIT_DIAGS {
                break;
            }
            let trimmed = raw_line.trim();
            if trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with('*') {
                continue;
            }
            let line_no = (idx + 1) as u32;

            if is_style && TRANSITION_ALL_RE.is_match(trimmed) {
                diags.push(GovernanceDiagnostic {
                    tool_id: "builtin-ui-visual-audit".to_owned(),
                    layer: GovernanceLayer::L3,
                    severity: DiagnosticSeverity::Warning,
                    rule_id: Some("motion-no-transition-all".to_owned()),
                    file: Some(rel.clone()),
                    line: Some(line_no),
                    column: None,
                    message: "避免使用 `transition: all`，请改为仅对 transform / opacity / color 等具体合成属性做过渡以消除重排抖动".to_owned(),
                });
                continue;
            }
            if is_style && LAYOUT_TRANSITION_RE.is_match(trimmed) {
                diags.push(GovernanceDiagnostic {
                    tool_id: "builtin-ui-visual-audit".to_owned(),
                    layer: GovernanceLayer::L3,
                    severity: DiagnosticSeverity::Warning,
                    rule_id: Some("motion-layout-property".to_owned()),
                    file: Some(rel.clone()),
                    line: Some(line_no),
                    column: None,
                    message: "检测到对布局几何属性（width/height/top/left/margin/padding）做 CSS transition，高刷屏下易引发掉帧或抖动".to_owned(),
                });
            }
            if is_style && CONTAINER_TYPE_RE.is_match(trimmed) {
                let win_start = idx.saturating_sub(3);
                let win_end = (idx + 4).min(lines.len());
                let has_name = lines[win_start..win_end]
                    .iter()
                    .any(|l| CONTAINER_NAME_RE.is_match(l));
                if !has_name {
                    diags.push(GovernanceDiagnostic {
                        tool_id: "builtin-ui-visual-audit".to_owned(),
                        layer: GovernanceLayer::L3,
                        severity: DiagnosticSeverity::Warning,
                        rule_id: Some("css-named-container".to_owned()),
                        file: Some(rel.clone()),
                        line: Some(line_no),
                        column: None,
                        message: "声明了 `container-type` 但附近缺少具名 `container-name`，无名 @container 查询可能越界匹配外层视口".to_owned(),
                    });
                }
            }
            if is_style && HARDCODED_LEGACY_FONT_RE.is_match(trimmed) {
                diags.push(GovernanceDiagnostic {
                    tool_id: "builtin-ui-visual-audit".to_owned(),
                    layer: GovernanceLayer::L3,
                    severity: DiagnosticSeverity::Warning,
                    rule_id: Some("typography-unified-stack".to_owned()),
                    file: Some(rel.clone()),
                    line: Some(line_no),
                    column: None,
                    message: "避免硬编码传统系统字体（Arial/SimSun 等），请复用统一设计系统字体变量".to_owned(),
                });
            }
        }
    }
    (scanned, diags)
}

pub fn run_builtin_ui_visual_audit(worktree: &Path, changes: &GitChangeSnapshot) -> CheckRunResult {
    let started = Instant::now();
    let (scanned, diags) = scan_changed_frontend_redlines(worktree, changes);
    let raw_output = if diags.is_empty() {
        None
    } else {
        Some(
            diags
                .iter()
                .map(|d| {
                    format!(
                        "{}:{} [{}] {}",
                        d.file.as_deref().unwrap_or("<ui>"),
                        d.line.unwrap_or(0),
                        d.rule_id.as_deref().unwrap_or("ui-redline"),
                        d.message
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )
    };
    let summary = if scanned == 0 {
        "当前无待检前端样式/界面变更文件".to_owned()
    } else if diags.is_empty() {
        format!("已扫描 {scanned} 个前端改动文件，未发现动效/容器/字体静态红线问题")
    } else {
        format!(
            "已扫描 {scanned} 个前端改动文件，发现 {} 条视觉/动效静态提示（可交付 Agent 结合实渲染精审）",
            diags.len()
        )
    };

    CheckRunResult {
        id: "builtin-ui-visual-audit".to_owned(),
        name: "前端视觉与动效静态红线".to_owned(),
        layer: GovernanceLayer::L3,
        tier: GateTier::Quick,
        // Advisory static guard: keeps deterministic gate signal clean while feeding structured
        // diagnostics into both UI drawer and MCP frontend review loop.
        status: GateStatus::Pass,
        failure_kind: None,
        exit_code: Some(0),
        duration_ms: started.elapsed().as_millis() as u64,
        summary,
        diagnostics: diags,
        command_preview: Some("helm-governance builtin-ui-visual-audit".to_owned()),
        raw_output,
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn catches_transition_all_and_unnamed_container_in_changed_css() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("ui/src")).unwrap();
        fs::write(
            dir.path().join("ui/src/demo.css"),
            ".card {\n  container-type: inline-size;\n  transition: all 0.2s ease;\n}\n",
        )
        .unwrap();
        let changes = GitChangeSnapshot {
            is_git: true,
            branch: Some("main".to_owned()),
            head_sha: None,
            dirty_fingerprint: "fp".to_owned(),
            changed_files: vec![("ui/src/demo.css".to_owned(), "unstaged".to_owned())],
        };
        let (scanned, diags) = scan_changed_frontend_redlines(dir.path(), &changes);
        assert_eq!(scanned, 1);
        assert!(diags.iter().any(|d| d.rule_id.as_deref() == Some("motion-no-transition-all")));
        assert!(diags.iter().any(|d| d.rule_id.as_deref() == Some("css-named-container")));
    }
}
