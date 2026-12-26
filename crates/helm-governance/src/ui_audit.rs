//! Built-in zero-dependency static UI / Motion / Typography / A11y redline scanner
//! and configurable project-level Visual Redline Hard Gate (Phase 2).
//!
//! Scans changed frontend files (`.css`, `.scss`, `.tsx`, `.jsx`, `.vue`, `.svelte`) in
//! milliseconds to catch high-signal visual/motion/a11y regressions without bundling any
//! browser runtime. Projects can switch between `advisory` (default, backward compatible)
//! and `blocking` (hard gate on governance runs and Agent turn-end `stop` hooks).

use crate::contract::{atomic_write_json, safe_project_dir};
use crate::models::{
    now_iso, CheckRunResult, DiagnosticSeverity, FailureKind, GateStatus, GateTier,
    GovernanceDiagnostic, GovernanceLayer,
};
use crate::policy::GitChangeSnapshot;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Instant;

const MAX_UI_AUDIT_FILES: usize = 60;
const MAX_UI_AUDIT_FILE_BYTES: u64 = 512 * 1024;
const MAX_UI_AUDIT_DIAGS: usize = 60;
const VISUAL_GATE_FILE_NAME: &str = "visual-gate.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VisualGateMode {
    /// Emits structured diagnostics without failing checks or blocking Agent stop hooks.
    #[default]
    Advisory,
    /// Fails `builtin-ui-visual-audit` and blocks Agent stop hooks when blocking redlines hit.
    Blocking,
}

impl VisualGateMode {
    pub fn parse_loose(raw: Option<&str>) -> Option<Self> {
        match raw?.trim().to_ascii_lowercase().as_str() {
            "advisory" | "warn" | "soft" => Some(Self::Advisory),
            "blocking" | "hard" | "strict" | "enforce" => Some(Self::Blocking),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Advisory => "advisory",
            Self::Blocking => "blocking",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualGatePolicy {
    #[serde(default)]
    pub mode: VisualGateMode,
    #[serde(default = "default_true", alias = "stop_hook_enabled")]
    pub stop_hook_enabled: bool,
    #[serde(default = "default_true", alias = "auto_record_lesson")]
    pub auto_record_lesson: bool,
    #[serde(default, alias = "disabled_rules")]
    pub disabled_rules: Vec<String>,
    #[serde(default, alias = "ignore_paths")]
    pub ignore_paths: Vec<String>,
    #[serde(default, alias = "updated_at", skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Default for VisualGatePolicy {
    fn default() -> Self {
        Self {
            mode: VisualGateMode::Advisory,
            stop_hook_enabled: true,
            auto_record_lesson: true,
            disabled_rules: Vec::new(),
            ignore_paths: Vec::new(),
            updated_at: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualRedlineRuleMeta {
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub blocking_by_default: bool,
    pub summary: &'static str,
}

pub const VISUAL_REDLINE_RULES: &[VisualRedlineRuleMeta] = &[
    VisualRedlineRuleMeta {
        id: "motion-no-transition-all",
        title: "禁止 transition: all",
        category: "motion",
        blocking_by_default: true,
        summary: "禁止在样式中使用 transition: all，必须显式限定合成层属性。",
    },
    VisualRedlineRuleMeta {
        id: "motion-layout-property",
        title: "禁止过渡布局几何属性",
        category: "motion",
        blocking_by_default: true,
        summary: "禁止对 width/height/top/left/margin/padding 做 CSS transition，改用 transform/opacity。",
    },
    VisualRedlineRuleMeta {
        id: "css-named-container",
        title: "容器查询必须具名",
        category: "ui",
        blocking_by_default: true,
        summary: "声明 container-type 时必须紧邻声明 container-name，避免无名 @container 越界匹配。",
    },
    VisualRedlineRuleMeta {
        id: "a11y-outline-none-no-ring",
        title: "禁止去焦点环且无替代态",
        category: "ui",
        blocking_by_default: true,
        summary: "交互元素或输入控件移除 outline 时必须在同上下文提供 focus-visible 焦点替代样式。",
    },
    VisualRedlineRuleMeta {
        id: "typography-unified-stack",
        title: "禁止硬编码旧系统字体",
        category: "ui",
        blocking_by_default: false,
        summary: "禁止硬编码 Arial / SimSun / Times New Roman / Comic Sans，须复用设计系统字体变量。",
    },
    VisualRedlineRuleMeta {
        id: "ui-inline-style-color",
        title: "组件内联硬编码色值",
        category: "ui",
        blocking_by_default: false,
        summary: "避免在 TSX/JSX/Vue/Svelte 内联 style 中硬编码十六进制色值，须复用 theme token。",
    },
    VisualRedlineRuleMeta {
        id: "css-important-abuse",
        title: "谨慎新增 !important",
        category: "ui",
        blocking_by_default: false,
        summary: "避免在新增样式中滥用 !important 破坏样式层级预算。",
    },
    VisualRedlineRuleMeta {
        id: "motion-keyframes-no-reduced",
        title: "动效缺少减弱动效降级",
        category: "motion",
        blocking_by_default: false,
        summary: "包含 @keyframes 动画的样式文件应配套 prefers-reduced-motion 降级处理。",
    },
];

static TRANSITION_DECL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s{;])transition(?:-property)?\s*:\s*([^;{}]+)")
        .expect("valid TRANSITION_DECL_RE")
});
static CSS_VAR_EXPR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)var\s*\([^)]*\)").expect("valid CSS_VAR_EXPR_RE")
});
static TRANSITION_ALL_VALUE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s,])all(?:$|[\s,])").expect("valid TRANSITION_ALL_VALUE_RE")
});
static LAYOUT_PROP_VALUE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s,])(?:width|height|top|left|right|bottom|margin|padding)(?:$|[\s,])")
        .expect("valid LAYOUT_PROP_VALUE_RE")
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
static CSS_OUTLINE_NONE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[\s{;])outline\s*:\s*(?:none|0)(?:\s*!important)?(?:$|[\s;}])")
        .expect("valid CSS_OUTLINE_NONE_RE")
});
static CLASS_OUTLINE_NONE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:class(?:Name)?\s*=|cn\s*\()[^>\n]*(?:^|[\s"'`])outline-none(?:$|[\s"'`])"#)
        .expect("valid CLASS_OUTLINE_NONE_RE")
});
static FOCUS_REPLACEMENT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:focus-visible|focus-within|box-shadow|ring-|outline-offset|focus:ring|focus:border|focus:outline|data-\[focus-visible\]|tabIndex=\{-1\}|aria-hidden)")
        .expect("valid FOCUS_REPLACEMENT_RE")
});
static INLINE_HEX_COLOR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:\bstyle\s*=\s*\{\{[^}]*(?:color|background|borderColor)\s*:\s*["']#[0-9a-f]{3,8}["']|\bstyle\s*=\s*["'][^"']*(?:color|background|border-color)\s*:\s*#[0-9a-f]{3,8})"#)
        .expect("valid INLINE_HEX_COLOR_RE")
});
static IMPORTANT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)!\s*important\b").expect("valid IMPORTANT_RE")
});
static KEYFRAMES_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)@keyframes\s+[a-z0-9_-]+").expect("valid KEYFRAMES_RE")
});

fn strip_comments_preserving_lines(content: &str, is_style: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_block = false;
    for raw_line in content.lines() {
        let bytes = raw_line.as_bytes();
        let mut i = 0usize;
        let mut buf = String::with_capacity(raw_line.len());
        let mut in_single = false;
        let mut in_double = false;
        while i < bytes.len() {
            if in_block {
                if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    in_block = false;
                    i += 2;
                    if !is_style && i < bytes.len() && bytes[i] == b'}' {
                        i += 1;
                    }
                    buf.push(' ');
                } else {
                    i += 1;
                }
                continue;
            }
            let b = bytes[i];
            if !in_double && b == b'\'' && (i == 0 || bytes[i - 1] != b'\\') {
                in_single = !in_single;
                buf.push('\'');
                i += 1;
                continue;
            }
            if !in_single && b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                in_double = !in_double;
                buf.push('"');
                i += 1;
                continue;
            }
            if !in_single && !in_double {
                if !is_style
                    && b == b'{'
                    && i + 2 < bytes.len()
                    && bytes[i + 1] == b'/'
                    && bytes[i + 2] == b'*'
                {
                    in_block = true;
                    i += 3;
                    continue;
                }
                if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    in_block = true;
                    i += 2;
                    continue;
                }
                if !is_style && b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    break;
                }
            }
            if let Some(ch) = raw_line[i..].chars().next() {
                buf.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        out.push(buf);
    }
    out
}

fn transition_decl_values_without_vars(line: &str) -> Vec<String> {
    TRANSITION_DECL_RE
        .captures_iter(line)
        .filter_map(|cap| cap.get(1).map(|m| CSS_VAR_EXPR_RE.replace_all(m.as_str(), " ").into_owned()))
        .collect()
}

fn visual_gate_policy_path(data_root: &Path, project_id: &str) -> Option<PathBuf> {
    safe_project_dir(data_root, project_id)
        .ok()
        .map(|dir| dir.join(VISUAL_GATE_FILE_NAME))
}

pub fn sanitize_visual_gate_policy(mut policy: VisualGatePolicy) -> VisualGatePolicy {
    let valid_ids: std::collections::HashSet<&str> =
        VISUAL_REDLINE_RULES.iter().map(|r| r.id).collect();
    policy.disabled_rules = policy
        .disabled_rules
        .into_iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| valid_ids.contains(s.as_str()))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    policy.ignore_paths = policy
        .ignore_paths
        .into_iter()
        .map(|s| s.trim().replace('\\', "/"))
        .filter(|s| !s.is_empty() && s.len() <= 160 && !s.contains(".."))
        .take(32)
        .collect();
    policy
}

pub fn load_visual_gate_policy(data_root: &Path, project_id: &str) -> VisualGatePolicy {
    let Some(path) = visual_gate_policy_path(data_root, project_id) else {
        return VisualGatePolicy::default();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return VisualGatePolicy::default();
    };
    serde_json::from_str::<VisualGatePolicy>(&raw)
        .map(sanitize_visual_gate_policy)
        .unwrap_or_default()
}

pub fn save_visual_gate_policy(
    data_root: &Path,
    project_id: &str,
    policy: VisualGatePolicy,
) -> Result<VisualGatePolicy, String> {
    let path = visual_gate_policy_path(data_root, project_id)
        .ok_or_else(|| "INVALID_PROJECT_ID".to_owned())?;
    let mut clean = sanitize_visual_gate_policy(policy);
    clean.updated_at = Some(now_iso());
    atomic_write_json(&path, &clean)?;
    Ok(clean)
}

fn is_frontend_file(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if lower.contains("node_modules/")
        || lower.contains("/dist/")
        || lower.starts_with("dist/")
        || lower.contains("design/desktop-reference/ui/")
        || lower.contains("design/desktop-reference/tray/")
        || lower.contains("ui/src/vendor/")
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

fn is_rule_enabled(policy: &VisualGatePolicy, rule_id: &str) -> bool {
    !policy
        .disabled_rules
        .iter()
        .any(|d| d.eq_ignore_ascii_case(rule_id))
}

fn is_path_ignored(policy: &VisualGatePolicy, rel: &str) -> bool {
    let norm = rel.replace('\\', "/").to_ascii_lowercase();
    policy.ignore_paths.iter().any(|p| {
        let needle = p.trim().replace('\\', "/").to_ascii_lowercase();
        !needle.is_empty() && (norm.starts_with(&needle) || norm.contains(&needle))
    })
}

fn blocking_severity(policy: &VisualGatePolicy, rule_blocking_default: bool) -> DiagnosticSeverity {
    if policy.mode == VisualGateMode::Blocking && rule_blocking_default {
        DiagnosticSeverity::Error
    } else {
        DiagnosticSeverity::Warning
    }
}

pub fn scan_changed_frontend_redlines(
    worktree: &Path,
    changes: &GitChangeSnapshot,
) -> (usize, Vec<GovernanceDiagnostic>) {
    scan_changed_frontend_redlines_with_policy(worktree, changes, &VisualGatePolicy::default())
}

pub fn scan_changed_frontend_redlines_with_policy(
    worktree: &Path,
    changes: &GitChangeSnapshot,
    policy: &VisualGatePolicy,
) -> (usize, Vec<GovernanceDiagnostic>) {
    let mut diags = Vec::new();
    let mut scanned = 0usize;
    for (rel, _) in &changes.changed_files {
        if scanned >= MAX_UI_AUDIT_FILES || diags.len() >= MAX_UI_AUDIT_DIAGS {
            break;
        }
        if !is_frontend_file(rel) || is_path_ignored(policy, rel) {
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
        let lower = rel.to_ascii_lowercase();
        let is_style = lower.ends_with(".css") || lower.ends_with(".scss");
        let is_component = !is_style;
        let lines = strip_comments_preserving_lines(&content, is_style);
        let file_has_reduced_motion = content.contains("prefers-reduced-motion")
            || content.contains("data-motion='reduced'")
            || content.contains("data-motion=\"reduced\"");
        let mut reported_keyframes_missing = false;

        for (idx, clean_line) in lines.iter().enumerate() {
            if diags.len() >= MAX_UI_AUDIT_DIAGS {
                break;
            }
            let trimmed = clean_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let line_no = (idx + 1) as u32;

            if is_style {
                let trans_vals = transition_decl_values_without_vars(trimmed);
                if is_rule_enabled(policy, "motion-no-transition-all")
                    && trans_vals
                        .iter()
                        .any(|v| TRANSITION_ALL_VALUE_RE.is_match(v))
                {
                    diags.push(GovernanceDiagnostic {
                        tool_id: "builtin-ui-visual-audit".to_owned(),
                        layer: GovernanceLayer::L3,
                        severity: blocking_severity(policy, true),
                        rule_id: Some("motion-no-transition-all".to_owned()),
                        file: Some(rel.clone()),
                        line: Some(line_no),
                        column: None,
                        message: "避免使用 `transition: all`，请改为仅对 transform / opacity / color 等具体合成属性做过渡以消除重排抖动".to_owned(),
                    });
                }
                if is_rule_enabled(policy, "motion-layout-property")
                    && trans_vals
                        .iter()
                        .any(|v| LAYOUT_PROP_VALUE_RE.is_match(v))
                {
                    diags.push(GovernanceDiagnostic {
                        tool_id: "builtin-ui-visual-audit".to_owned(),
                        layer: GovernanceLayer::L3,
                        severity: blocking_severity(policy, true),
                        rule_id: Some("motion-layout-property".to_owned()),
                        file: Some(rel.clone()),
                        line: Some(line_no),
                        column: None,
                        message: "检测到对布局几何属性（width/height/top/left/margin/padding）做 CSS transition，高刷屏下易引发掉帧或抖动".to_owned(),
                    });
                }
            }
            if is_style
                && is_rule_enabled(policy, "css-named-container")
                && CONTAINER_TYPE_RE.is_match(trimmed)
            {
                let win_start = idx.saturating_sub(3);
                let win_end = (idx + 4).min(lines.len());
                let has_name = lines[win_start..win_end]
                    .iter()
                    .any(|l| CONTAINER_NAME_RE.is_match(l));
                if !has_name {
                    diags.push(GovernanceDiagnostic {
                        tool_id: "builtin-ui-visual-audit".to_owned(),
                        layer: GovernanceLayer::L3,
                        severity: blocking_severity(policy, true),
                        rule_id: Some("css-named-container".to_owned()),
                        file: Some(rel.clone()),
                        line: Some(line_no),
                        column: None,
                        message: "声明了 `container-type` 但附近缺少具名 `container-name`，无名 @container 查询可能越界匹配外层视口".to_owned(),
                    });
                }
            }
            let outline_hit = if is_style {
                CSS_OUTLINE_NONE_RE.is_match(trimmed)
            } else {
                CLASS_OUTLINE_NONE_RE.is_match(trimmed)
            };
            if is_rule_enabled(policy, "a11y-outline-none-no-ring") && outline_hit {
                let win_start = idx.saturating_sub(6);
                let win_end = (idx + 7).min(lines.len());
                let has_replacement = lines[win_start..win_end]
                    .iter()
                    .any(|l| FOCUS_REPLACEMENT_RE.is_match(l));
                if !has_replacement {
                    diags.push(GovernanceDiagnostic {
                        tool_id: "builtin-ui-visual-audit".to_owned(),
                        layer: GovernanceLayer::L3,
                        severity: blocking_severity(policy, true),
                        rule_id: Some("a11y-outline-none-no-ring".to_owned()),
                        file: Some(rel.clone()),
                        line: Some(line_no),
                        column: None,
                        message: "移除默认 outline 后附近未见 focus-visible / ring / box-shadow 替代焦点环，将导致键盘焦点不可见（WCAG 2.4.7）".to_owned(),
                    });
                }
            }
            if is_style
                && is_rule_enabled(policy, "typography-unified-stack")
                && HARDCODED_LEGACY_FONT_RE.is_match(trimmed)
            {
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
            if is_component
                && is_rule_enabled(policy, "ui-inline-style-color")
                && INLINE_HEX_COLOR_RE.is_match(trimmed)
            {
                diags.push(GovernanceDiagnostic {
                    tool_id: "builtin-ui-visual-audit".to_owned(),
                    layer: GovernanceLayer::L3,
                    severity: DiagnosticSeverity::Warning,
                    rule_id: Some("ui-inline-style-color".to_owned()),
                    file: Some(rel.clone()),
                    line: Some(line_no),
                    column: None,
                    message: "组件内联 style 中硬编码了十六进制色值，浅/深色模式下易失配，请改用主题 CSS 变量".to_owned(),
                });
            }
            if is_style
                && is_rule_enabled(policy, "css-important-abuse")
                && IMPORTANT_RE.is_match(trimmed)
            {
                diags.push(GovernanceDiagnostic {
                    tool_id: "builtin-ui-visual-audit".to_owned(),
                    layer: GovernanceLayer::L3,
                    severity: DiagnosticSeverity::Warning,
                    rule_id: Some("css-important-abuse".to_owned()),
                    file: Some(rel.clone()),
                    line: Some(line_no),
                    column: None,
                    message: "样式中出现 `!important`，请优先通过图层或选择器结构解决优先级冲突".to_owned(),
                });
            }
            if is_style
                && !reported_keyframes_missing
                && !file_has_reduced_motion
                && is_rule_enabled(policy, "motion-keyframes-no-reduced")
                && KEYFRAMES_RE.is_match(trimmed)
            {
                reported_keyframes_missing = true;
                diags.push(GovernanceDiagnostic {
                    tool_id: "builtin-ui-visual-audit".to_owned(),
                    layer: GovernanceLayer::L3,
                    severity: DiagnosticSeverity::Warning,
                    rule_id: Some("motion-keyframes-no-reduced".to_owned()),
                    file: Some(rel.clone()),
                    line: Some(line_no),
                    column: None,
                    message: "文件定义了 `@keyframes` 动画但未见 `prefers-reduced-motion` 降级规则，请补全减弱动效适配".to_owned(),
                });
            }
        }
    }
    (scanned, diags)
}

pub fn run_builtin_ui_visual_audit(worktree: &Path, changes: &GitChangeSnapshot) -> CheckRunResult {
    run_builtin_ui_visual_audit_with_policy(worktree, changes, &VisualGatePolicy::default())
}

pub fn run_builtin_ui_visual_audit_with_policy(
    worktree: &Path,
    changes: &GitChangeSnapshot,
    policy: &VisualGatePolicy,
) -> CheckRunResult {
    let started = Instant::now();
    let (scanned, diags) = scan_changed_frontend_redlines_with_policy(worktree, changes, policy);
    let blocking_hits = diags
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .count();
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
    let hard_failed = policy.mode == VisualGateMode::Blocking && blocking_hits > 0;
    let summary = if scanned == 0 {
        "当前无待检前端样式/界面变更文件".to_owned()
    } else if diags.is_empty() {
        format!(
            "已扫描 {scanned} 个前端改动文件，未发现视觉/动效/无障碍红线问题（{}）",
            if policy.mode == VisualGateMode::Blocking {
                "硬门禁已开启"
            } else {
                "提示模式"
            }
        )
    } else if hard_failed {
        format!(
            "视觉红线硬门禁拦截：扫描 {scanned} 个前端文件，命中 {blocking_hits} 项阻断红线（共 {} 条发现），请修复后再结束回合",
            diags.len()
        )
    } else {
        format!(
            "已扫描 {scanned} 个前端改动文件，发现 {} 条视觉/动效静态提示（可开启硬门禁或交付 Agent 精审）",
            diags.len()
        )
    };

    CheckRunResult {
        id: "builtin-ui-visual-audit".to_owned(),
        name: "前端视觉与动效静态红线".to_owned(),
        layer: GovernanceLayer::L3,
        tier: GateTier::Quick,
        status: if hard_failed {
            GateStatus::Fail
        } else {
            GateStatus::Pass
        },
        failure_kind: if hard_failed {
            Some(FailureKind::CodeDefect)
        } else {
            None
        },
        exit_code: Some(if hard_failed { 2 } else { 0 }),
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

    #[test]
    fn blocking_mode_fails_gate_on_outline_none_and_persists_policy() {
        let dir = tempdir().unwrap();
        let data = dir.path().join("data");
        let repo = dir.path().join("repo");
        fs::create_dir_all(repo.join("ui/src/pages")).unwrap();
        fs::write(
            repo.join("ui/src/pages/demo.tsx"),
            "export const Box = () => <textarea className=\"w-full outline-none\" />;\n",
        )
        .unwrap();
        let changes = GitChangeSnapshot {
            is_git: true,
            branch: Some("main".to_owned()),
            head_sha: None,
            dirty_fingerprint: "fp2".to_owned(),
            changed_files: vec![("ui/src/pages/demo.tsx".to_owned(), "unstaged".to_owned())],
        };

        // Default advisory passes with warning
        let advisory = run_builtin_ui_visual_audit(&repo, &changes);
        assert_eq!(advisory.status, GateStatus::Pass);
        assert!(advisory
            .diagnostics
            .iter()
            .any(|d| d.rule_id.as_deref() == Some("a11y-outline-none-no-ring")));

        // Blocking policy persists and fails gate with exit_code 2
        let saved = save_visual_gate_policy(
            &data,
            "proj-demo",
            VisualGatePolicy {
                mode: VisualGateMode::Blocking,
                stop_hook_enabled: true,
                auto_record_lesson: true,
                disabled_rules: Vec::new(),
                ignore_paths: Vec::new(),
                updated_at: None,
            },
        )
        .unwrap();
        let loaded = load_visual_gate_policy(&data, "proj-demo");
        assert_eq!(loaded.mode, VisualGateMode::Blocking);
        assert_eq!(saved.mode, VisualGateMode::Blocking);

        let blocked = run_builtin_ui_visual_audit_with_policy(&repo, &changes, &loaded);
        assert_eq!(blocked.status, GateStatus::Fail);
        assert_eq!(blocked.exit_code, Some(2));
        assert_eq!(blocked.failure_kind, Some(FailureKind::CodeDefect));
    }

    #[test]
    fn avoids_false_positives_on_hyphenated_css_vars_comments_and_focus_within() {
        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("ui/src")).unwrap();
        fs::write(
            dir.path().join("ui/src/clean.css"),
            r#"
/* multiline comment
   transition: all 0.2s;
   outline: none;
*/
.btn {
  transition: border-top-color 150ms var(--ease-all), stroke-width 80ms var(--motion-top), opacity 160ms;
}
.btn:focus-visible {
  outline: none;
  box-shadow: 0 0 0 2px var(--accent-text);
}
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("ui/src/clean.tsx"),
            r#"
const RULE_IDS = ["a11y-outline-none-no-ring"];
{/* JSX comment className="outline-none" */}
export const InputWrap = () => (
  <div className="focus-within:border-accent">
    <input className="w-full outline-none" />
  </div>
);
export const Modal = () => <div tabIndex={-1} className="outline-none" />;
"#,
        )
        .unwrap();
        // Also verify same line with multiple defects catches both
        fs::write(
            dir.path().join("ui/src/multi.css"),
            ".x { transition: all 0.2s !important; }\n",
        )
        .unwrap();

        let changes = GitChangeSnapshot {
            is_git: true,
            branch: Some("main".to_owned()),
            head_sha: None,
            dirty_fingerprint: "fp3".to_owned(),
            changed_files: vec![
                ("ui/src/clean.css".to_owned(), "unstaged".to_owned()),
                ("ui/src/clean.tsx".to_owned(), "unstaged".to_owned()),
                ("ui/src/multi.css".to_owned(), "unstaged".to_owned()),
            ],
        };
        let policy = VisualGatePolicy {
            mode: VisualGateMode::Blocking,
            ..Default::default()
        };
        let (scanned, diags) = scan_changed_frontend_redlines_with_policy(dir.path(), &changes, &policy);
        assert_eq!(scanned, 3);
        assert!(
            !diags.iter().any(|d| d.file.as_deref() == Some("ui/src/clean.css")),
            "clean.css must have zero false positives: {:?}",
            diags
        );
        assert!(
            !diags.iter().any(|d| d.file.as_deref() == Some("ui/src/clean.tsx")),
            "clean.tsx must have zero false positives: {:?}",
            diags
        );
        assert!(diags.iter().any(|d| d.file.as_deref() == Some("ui/src/multi.css") && d.rule_id.as_deref() == Some("motion-no-transition-all")));
        assert!(diags.iter().any(|d| d.file.as_deref() == Some("ui/src/multi.css") && d.rule_id.as_deref() == Some("css-important-abuse")));
    }
}
