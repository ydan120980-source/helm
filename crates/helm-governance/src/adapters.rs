//! Deterministic gate adapters (L2–L6), structured diagnostic parsers,
//! honest coverage aggregation, and compact fix-prompt synthesis for external Agents.

use crate::approval::evaluate_violations_with_approvals;
use crate::cycle_scan::scan_circular_dependencies;
use crate::doctor::{detect_repo_profile, DetectedRepoProfile};
use crate::models::{
    CheckRunResult, CoverageSummary, DiagnosticSeverity, FailureKind, FileApproval, GateStatus,
    GateTier, GovernanceDiagnostic, GovernanceLayer, OverallStatus, ProtectedPathsPolicy,
    ProtectedViolation, TaskContract, ToolchainDoctorReport, ViolationReason,
};
use crate::ui_audit::{run_builtin_ui_visual_audit_with_policy, VisualGatePolicy};
use crate::policy::GitChangeSnapshot;
use crate::runner::{find_executable, run_command, RunSpec};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

const MAX_DIAGNOSTICS_PER_CHECK: usize = 60;
const MAX_RAW_OUTPUT_BYTES: usize = 24 * 1024;

fn format_redacted_raw_output(stdout: &str, stderr: &str) -> Option<String> {
    let mut combined = String::new();
    let s_out = stdout.trim();
    let s_err = stderr.trim();
    if !s_err.is_empty() {
        combined.push_str(s_err);
    }
    if !s_out.is_empty() {
        if !combined.is_empty() {
            combined.push_str("\n--- stdout ---\n");
        }
        combined.push_str(s_out);
    }
    if combined.is_empty() {
        return None;
    }
    let redacted = redact_secret_patterns(&combined);
    if redacted.len() <= MAX_RAW_OUTPUT_BYTES {
        return Some(redacted);
    }
    let mut end = MAX_RAW_OUTPUT_BYTES;
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    Some(format!(
        "{}\n... [日志已截断，仅展示前 {} KB]",
        &redacted[..end],
        MAX_RAW_OUTPUT_BYTES / 1024
    ))
}

fn doctor_says_missing(doctor: &ToolchainDoctorReport, tool_id: &str) -> bool {
    doctor
        .tools
        .iter()
        .any(|t| t.id == tool_id && t.applicable && !t.installed)
}

/// Ephemeral `CARGO_TARGET_DIR` RAII guard for governance Rust checks (`cargo clippy` / `cargo test`).
/// Always isolates compilation artifacts away from the user's repo `target/` (and avoids MinGW
/// non-ASCII linker failures on Windows) AND deletes the temporary directory on drop so multi-GB
/// build caches never accumulate silently on disk.
struct TempCargoTargetGuard {
    dir: Option<std::path::PathBuf>,
}

impl Drop for TempCargoTargetGuard {
    fn drop(&mut self) {
        if let Some(ref dir) = self.dir {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn attach_safe_cargo_target_dir(spec: &mut RunSpec, worktree: &Path) -> TempCargoTargetGuard {
    for (k, v) in [
        ("CARGO_PROFILE_DEV_DEBUG", "0"),
        ("CARGO_PROFILE_TEST_DEBUG", "0"),
        ("CARGO_INCREMENTAL", "0"),
    ] {
        if std::env::var_os(k).is_none() {
            spec.env.insert(k.to_owned(), v.to_owned());
        }
    }
    if std::env::var_os("CARGO_TARGET_DIR").is_some() {
        return TempCargoTargetGuard { dir: None };
    }
    let path_str = worktree.to_string_lossy();
    let mut h = Sha256::new();
    h.update(path_str.as_bytes());
    let tag = &format!("{:x}", h.finalize())[..10];
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0u128, |d| d.as_millis());
    let safe_dir = std::env::temp_dir().join(format!(
        "helm-gov-cargo-{tag}-{}-{}",
        std::process::id(),
        stamp % 100_000
    ));
    spec.env.insert(
        "CARGO_TARGET_DIR".to_owned(),
        safe_dir.to_string_lossy().into_owned(),
    );
    TempCargoTargetGuard {
        dir: Some(safe_dir),
    }
}

static TSC_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([^\s(][^(]*)\((\d+),(\d+)\):\s*(error|warning)\s+(TS\d+):\s*(.+)$")
        .expect("valid TSC_LINE_RE")
});
static GENERIC_FILE_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([A-Za-z0-9_./\\-]+\.[A-Za-z0-9]+):(\d+)(?::(\d+))?\s*[:\-]\s*(.+)$")
        .expect("valid GENERIC_FILE_LINE_RE")
});
static PRIVATE_KEY_BLOCK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|$)")
        .expect("valid PRIVATE_KEY_BLOCK_RE")
});
static TOKEN_SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:github_pat|ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9_]{12,}\b|\bsk-(?:ant|proj|live|test)?-?[A-Za-z0-9_-]{16,}\b|\bAIzaSy[A-Za-z0-9_-]{20,}\b|\bAKIA[0-9A-Z]{16}\b|\bxox[baprs]-[A-Za-z0-9-]{12,}\b")
        .expect("valid TOKEN_SECRET_RE")
});
static BEARER_SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(Bearer\s+)[A-Za-z0-9._~+/=-]{16,}\b")
        .expect("valid BEARER_SECRET_RE")
});
static ASSIGN_SECRET_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(\b(?:api[_-]?key|access[_-]?token|secret[_-]?key|client[_-]?secret|password|passwd|private[_-]?key)\s*[:=]\s*["']?)[A-Za-z0-9._~+/=-]{12,}(["']?)"#)
        .expect("valid ASSIGN_SECRET_RE")
});

fn truncate_msg(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim().replace(['\r', '\n'], " ");
    if trimmed.chars().count() <= max_chars {
        trimmed
    } else {
        let mut s: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

fn not_run_check(
    id: &str,
    name: &str,
    layer: GovernanceLayer,
    tier: GateTier,
    install_hint: &str,
) -> CheckRunResult {
    CheckRunResult {
        id: id.to_owned(),
        name: name.to_owned(),
        layer,
        tier,
        status: GateStatus::NotRun,
        failure_kind: None,
        exit_code: None,
        duration_ms: 0,
        summary: format!("本机未安装，未执行（不计为通过；安装提示：{install_hint}）"),
        diagnostics: Vec::new(),
        command_preview: None,
        raw_output: None,
        truncated: false,
    }
}

pub(crate) fn run_protected_paths_check(
    worktree: &Path,
    worktree_id: &str,
    changes: &GitChangeSnapshot,
    policy: &ProtectedPathsPolicy,
    contract: Option<&TaskContract>,
    approvals: &[FileApproval],
) -> (CheckRunResult, Vec<ProtectedViolation>) {
    let started = Instant::now();
    let eval = evaluate_violations_with_approvals(
        worktree,
        worktree_id,
        &changes.changed_files,
        policy,
        contract,
        approvals,
    );
    let violations = eval.active;
    let approved = eval.approved;
    let diagnostics: Vec<GovernanceDiagnostic> = violations
        .iter()
        .take(MAX_DIAGNOSTICS_PER_CHECK)
        .map(|v| {
            let rule_hint = v
                .matched_rule
                .as_deref()
                .map(|r| format!("，命中规则 `{r}`"))
                .unwrap_or_default();
            let (rule, msg) = match v.reason {
                ViolationReason::ProtectedPath => (
                    "protected-path-modified",
                    format!(
                        "改动了受保护治理文件 ({}{})，必须由人工明确批准后才能放行",
                        v.source, rule_hint
                    ),
                ),
                ViolationReason::ForbiddenPath => (
                    "contract-forbidden-path",
                    format!("改动命中任务合同禁止路径 ({}{})", v.source, rule_hint),
                ),
                ViolationReason::OutsideAllowedPaths => (
                    "contract-out-of-scope",
                    format!("改动超出任务合同允许路径范围 ({}{})", v.source, rule_hint),
                ),
            };
            GovernanceDiagnostic {
                tool_id: "protected-paths".to_owned(),
                layer: GovernanceLayer::L6,
                severity: DiagnosticSeverity::Error,
                rule_id: Some(rule.to_owned()),
                file: Some(v.path.clone()),
                line: None,
                column: None,
                message: msg,
            }
        })
        .collect();

    let mut raw_lines = Vec::new();
    for v in &violations {
        let sha_short = v
            .content_sha256
            .as_deref()
            .map(|s| &s[..s.len().min(8)])
            .unwrap_or("-");
        let rule = v.matched_rule.as_deref().unwrap_or("-");
        raw_lines.push(format!(
            "[BLOCKED] {} | reason={:?} | source={} | rule={} | sha256={}",
            v.path, v.reason, v.source, rule, sha_short
        ));
    }
    for a in &approved {
        let sha_short = &a.approval.content_sha256[..a.approval.content_sha256.len().min(8)];
        raw_lines.push(format!(
            "[APPROVED] {} | reason={:?} | sha256={} | approved_at={} | note={}",
            a.path, a.reason, sha_short, a.approval.approved_at, a.approval.note
        ));
    }
    let raw_output = if raw_lines.is_empty() {
        None
    } else {
        Some(raw_lines.join("\n"))
    };

    let (status, summary) = if violations.is_empty() {
        (
            GateStatus::Pass,
            if !changes.is_git {
                "非 Git 目录，跳过 Diff 越界检查".to_owned()
            } else if !approved.is_empty() {
                format!(
                    "已校验 {} 个变更文件，其中 {} 处受保护改动已人工批准放行，无未处理越界",
                    changes.changed_files.len(),
                    approved.len()
                )
            } else {
                format!(
                    "已校验 {} 个变更文件，未触碰受保护路径或合同越界范围",
                    changes.changed_files.len()
                )
            },
        )
    } else {
        (
            GateStatus::Blocked,
            format!("检测到 {} 处受保护路径或任务范围违规，已阻断放行", violations.len()),
        )
    };

    let check = CheckRunResult {
        id: "protected-paths".to_owned(),
        name: "受保护路径与合同边界守卫".to_owned(),
        layer: GovernanceLayer::L6,
        tier: GateTier::Quick,
        status,
        failure_kind: None,
        exit_code: Some(if violations.is_empty() { 0 } else { 2 }),
        duration_ms: started.elapsed().as_millis() as u64,
        summary,
        diagnostics,
        command_preview: Some("helm-governance protected-paths diff".to_owned()),
        raw_output,
        truncated: violations.len() > MAX_DIAGNOSTICS_PER_CHECK,
    };
    (check, violations)
}

fn run_builtin_cycle_check(worktree: &Path) -> CheckRunResult {
    let started = Instant::now();
    let mut diags = scan_circular_dependencies(worktree);
    let total = diags.len();
    let raw_output = if diags.is_empty() {
        None
    } else {
        Some(
            diags
                .iter()
                .map(|d| {
                    format!(
                        "{}: {}",
                        d.file.as_deref().unwrap_or("<module>"),
                        d.message
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )
    };
    let truncated = total > MAX_DIAGNOSTICS_PER_CHECK;
    diags.truncate(MAX_DIAGNOSTICS_PER_CHECK);

    CheckRunResult {
        id: "builtin-cycle-scan".to_owned(),
        name: "内置循环依赖扫描 (Tarjan SCC)".to_owned(),
        layer: GovernanceLayer::L2,
        tier: GateTier::Quick,
        status: if total == 0 {
            GateStatus::Pass
        } else {
            GateStatus::Fail
        },
        failure_kind: if total == 0 { None } else { Some(FailureKind::CodeDefect) },
        exit_code: Some(if total == 0 { 0 } else { 1 }),
        duration_ms: started.elapsed().as_millis() as u64,
        summary: if total == 0 {
            "未发现 TS/JS 或 Rust Crate 内模块循环依赖".to_owned()
        } else {
            format!("发现 {total} 处模块循环依赖")
        },
        diagnostics: diags,
        command_preview: Some("helm-governance builtin-cycle-scan".to_owned()),
        raw_output,
        truncated,
    }
}

fn parse_gitleaks_json(stdout: &str, diags: &mut Vec<GovernanceDiagnostic>) {
    // Never copy secret bytes (`Secret` / `Match`); only keep RuleID + File + StartLine + Description.
    if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(stdout) {
        for item in items {
            if diags.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                break;
            }
            let rule = item.get("RuleID").and_then(Value::as_str).map(str::to_owned);
            let file = item.get("File").and_then(Value::as_str).map(|s| s.replace('\\', "/"));
            let line = item.get("StartLine").and_then(Value::as_u64).map(|n| n as u32);
            let desc = item
                .get("Description")
                .and_then(Value::as_str)
                .unwrap_or("疑似硬编码密钥或敏感凭据（内容已脱敏）");
            diags.push(GovernanceDiagnostic {
                tool_id: "gitleaks".to_owned(),
                layer: GovernanceLayer::L5,
                severity: DiagnosticSeverity::Error,
                rule_id: rule,
                file,
                line,
                column: None,
                message: truncate_msg(desc, 180),
            });
        }
    }
}

fn run_gitleaks(
    worktree: &Path,
    tier: GateTier,
    changes: &GitChangeSnapshot,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    let exe = if doctor_says_missing(doctor, "gitleaks") {
        None
    } else {
        find_executable(&["gitleaks.exe", "gitleaks"], &[])
    };
    let Some(exe) = exe else {
        return not_run_check(
            "gitleaks",
            "Gitleaks（密钥防泄露）",
            GovernanceLayer::L5,
            GateTier::Quick,
            "winget install Gitleaks.Gitleaks",
        );
    };

    // In Tier 1 / Tier 2 on Git worktrees, scan ONLY changed existing files (<= 30 files, <= 2 MiB)
    // so `node_modules/` and `target/` never stall Quick checks; Tier 3 runs full directory scan.
    if tier != GateTier::Full && changes.is_git {
        let mut scan_targets: Vec<String> = Vec::new();
        for (rel, _) in &changes.changed_files {
            let full = worktree.join(rel);
            if let Ok(meta) = fs::symlink_metadata(&full) {
                if !meta.file_type().is_symlink() && meta.is_file() && meta.len() <= 2 * 1024 * 1024 {
                    scan_targets.push(rel.clone());
                }
            }
        }
        if scan_targets.is_empty() {
            return CheckRunResult {
                id: "gitleaks".to_owned(),
                name: "Gitleaks（密钥防泄露）".to_owned(),
                layer: GovernanceLayer::L5,
                tier: GateTier::Quick,
                status: GateStatus::Pass,
                failure_kind: None,
                exit_code: Some(0),
                duration_ms: 0,
                summary: "当前工作区无待检变更文件（全仓扫描请运行合并前全量 Tier 3）".to_owned(),
                diagnostics: Vec::new(),
                command_preview: Some("gitleaks dir <changed-files> --redact".to_owned()),
                raw_output: None,
                truncated: false,
            };
        }
        if scan_targets.len() <= 30 {
            let started = Instant::now();
            let mut diags = Vec::new();
            let mut raw_chunks = Vec::new();
            let mut truncated = false;
            let mut any_failed = false;
            let mut last_exit = Some(0);
            for rel in &scan_targets {
                if is_canceled() {
                    return CheckRunResult {
                        id: "gitleaks".to_owned(),
                        name: "Gitleaks（密钥防泄露）".to_owned(),
                        layer: GovernanceLayer::L5,
                        tier: GateTier::Quick,
                        status: GateStatus::Blocked,
                        failure_kind: Some(FailureKind::Canceled),
                        exit_code: None,
                        duration_ms: started.elapsed().as_millis() as u64,
                        summary: "已被新的体检请求取消".to_owned(),
                        diagnostics: Vec::new(),
                        command_preview: Some("gitleaks dir <changed-files> --redact".to_owned()),
                        raw_output: None,
                        truncated: false,
                    };
                }
                let safe_rel = if rel.starts_with("./") {
                    rel.clone()
                } else {
                    format!("./{rel}")
                };
                let mut spec = RunSpec::new(
                    exe.clone(),
                    vec![
                        "dir".to_owned(),
                        safe_rel,
                        "--no-banner".to_owned(),
                        "--redact".to_owned(),
                        "--report-format".to_owned(),
                        "json".to_owned(),
                        "--report-path".to_owned(),
                        "-".to_owned(),
                        "--exit-code".to_owned(),
                        "1".to_owned(),
                    ],
                    worktree.to_path_buf(),
                );
                spec.timeout = Duration::from_secs(8);
                match run_command(&spec, is_canceled) {
                    Err(code) => {
                        return CheckRunResult {
                            id: "gitleaks".to_owned(),
                            name: "Gitleaks（密钥防泄露）".to_owned(),
                            layer: GovernanceLayer::L5,
                            tier: GateTier::Quick,
                            status: GateStatus::Blocked,
                            failure_kind: Some(FailureKind::EnvironmentBlocked),
                            exit_code: None,
                            duration_ms: started.elapsed().as_millis() as u64,
                            summary: format!("Gitleaks 启动失败：{code}"),
                            diagnostics: Vec::new(),
                            command_preview: Some(format!("gitleaks dir {rel} --redact")),
                            raw_output: None,
                            truncated: false,
                        };
                    }
                    Ok(out) => {
                        if out.canceled || out.timed_out {
                            return CheckRunResult {
                                id: "gitleaks".to_owned(),
                                name: "Gitleaks（密钥防泄露）".to_owned(),
                                layer: GovernanceLayer::L5,
                                tier: GateTier::Quick,
                                status: GateStatus::Blocked,
                                failure_kind: Some(if out.canceled { FailureKind::Canceled } else { FailureKind::Timeout }),
                                exit_code: out.exit_code,
                                duration_ms: started.elapsed().as_millis() as u64,
                                summary: if out.canceled {
                                    "已被新的体检请求取消".to_owned()
                                } else {
                                    format!("Gitleaks 扫描 `{rel}` 超时")
                                },
                                diagnostics: diags,
                                command_preview: Some(format!("gitleaks dir {rel} --redact")),
                                raw_output: format_redacted_raw_output(&out.stdout, &out.stderr),
                                truncated: out.truncated || truncated,
                            };
                        }
                        truncated |= out.truncated;
                        parse_gitleaks_json(&out.stdout, &mut diags);
                        if !out.success() {
                            any_failed = true;
                            last_exit = out.exit_code;
                            if let Some(chunk) = format_redacted_raw_output(&out.stdout, &out.stderr) {
                                raw_chunks.push(format!("[{rel}]\n{chunk}"));
                            }
                        }
                    }
                }
            }
            let ok = !any_failed && diags.is_empty();
            return CheckRunResult {
                id: "gitleaks".to_owned(),
                name: "Gitleaks（密钥防泄露）".to_owned(),
                layer: GovernanceLayer::L5,
                tier: GateTier::Quick,
                status: if ok { GateStatus::Pass } else { GateStatus::Fail },
                failure_kind: if ok { None } else { Some(FailureKind::CodeDefect) },
                exit_code: last_exit,
                duration_ms: started.elapsed().as_millis() as u64,
                summary: if ok {
                    format!("已扫描 {} 个变更文件，未发现硬编码密钥或敏感凭据泄露", scan_targets.len())
                } else {
                    format!("在变更文件中检测到 {} 处疑似密钥泄露（值已脱敏）", diags.len().max(1))
                },
                diagnostics: diags,
                command_preview: Some(format!("gitleaks dir <{} changed files> --redact", scan_targets.len())),
                raw_output: if raw_chunks.is_empty() { None } else { format_redacted_raw_output(&raw_chunks.join("\n\n"), "") },
                truncated,
            };
        }
    }

    let mut spec = RunSpec::new(
        exe,
        vec![
            "dir".to_owned(),
            ".".to_owned(),
            "--no-banner".to_owned(),
            "--redact".to_owned(),
            "--report-format".to_owned(),
            "json".to_owned(),
            "--report-path".to_owned(),
            "-".to_owned(),
            "--exit-code".to_owned(),
            "1".to_owned(),
        ],
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(if tier == GateTier::Full { 45 } else { 25 });
    let preview = "gitleaks dir . --no-banner --redact --report-format json".to_owned();
    match run_command(&spec, is_canceled) {
        Err(code) => CheckRunResult {
            id: "gitleaks".to_owned(),
            name: "Gitleaks（密钥防泄露）".to_owned(),
            layer: GovernanceLayer::L5,
            tier: GateTier::Quick,
            status: GateStatus::Blocked,
            failure_kind: Some(FailureKind::EnvironmentBlocked),
            exit_code: None,
            duration_ms: 0,
            summary: format!("Gitleaks 启动失败：{code}"),
            diagnostics: Vec::new(),
            command_preview: Some(preview),
            raw_output: None,
            truncated: false,
        },
        Ok(out) => {
            if out.canceled || out.timed_out {
                return CheckRunResult {
                    id: "gitleaks".to_owned(),
                    name: "Gitleaks（密钥防泄露）".to_owned(),
                    layer: GovernanceLayer::L5,
                    tier: GateTier::Quick,
                    status: GateStatus::Blocked,
                    failure_kind: Some(if out.canceled { FailureKind::Canceled } else { FailureKind::Timeout }),
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: if out.canceled {
                        "已被新的体检请求取消".to_owned()
                    } else {
                        format!("Gitleaks 扫描超时（>{}s）", spec.timeout.as_secs())
                    },
                    diagnostics: Vec::new(),
                    command_preview: Some(preview),
                    raw_output: format_redacted_raw_output(&out.stdout, &out.stderr),
                    truncated: out.truncated,
                };
            }
            let mut diags = Vec::new();
            parse_gitleaks_json(&out.stdout, &mut diags);
            let ok = out.success() && diags.is_empty();
            CheckRunResult {
                id: "gitleaks".to_owned(),
                name: "Gitleaks（密钥防泄露）".to_owned(),
                layer: GovernanceLayer::L5,
                tier: GateTier::Quick,
                status: if ok { GateStatus::Pass } else { GateStatus::Fail },
                failure_kind: if ok { None } else { Some(FailureKind::CodeDefect) },
                exit_code: out.exit_code,
                duration_ms: out.duration_ms,
                summary: if ok {
                    "未发现硬编码密钥或敏感凭据泄露".to_owned()
                } else {
                    format!("检测到 {} 处疑似密钥泄露（值已脱敏）", diags.len().max(1))
                },
                diagnostics: diags,
                command_preview: Some(preview),
                raw_output: format_redacted_raw_output(&out.stdout, &out.stderr),
                truncated: out.truncated,
            }
        }
    }
}

fn run_deslop_please(worktree: &Path, is_canceled: &(dyn Fn() -> bool + Sync)) -> CheckRunResult {
    let Some(exe) = find_executable(&["deslop-please.exe", "deslop-please"], &[]) else {
        return not_run_check(
            "deslop-please",
            "deslop-please（宏观架构门禁）",
            GovernanceLayer::L2,
            GateTier::Quick,
            "cargo install deslop-please",
        );
    };
    let mut args = Vec::new();
    let allow_file = worktree.join(".deslop-please.allow");
    if allow_file.is_file() {
        args.push("--allow".to_owned());
        args.push(".deslop-please.allow".to_owned());
    }
    let preview = if args.is_empty() {
        "deslop-please".to_owned()
    } else {
        format!("deslop-please {}", args.join(" "))
    };
    let mut spec = RunSpec::new(exe, args, worktree.to_path_buf());
    spec.timeout = Duration::from_secs(25);
    match run_command(&spec, is_canceled) {
        Err(code) => CheckRunResult {
            id: "deslop-please".to_owned(),
            name: "deslop-please（宏观架构门禁）".to_owned(),
            layer: GovernanceLayer::L2,
            tier: GateTier::Quick,
            status: GateStatus::Blocked,
            failure_kind: Some(FailureKind::EnvironmentBlocked),
            exit_code: None,
            duration_ms: 0,
            summary: format!("deslop-please 启动失败：{code}"),
            diagnostics: Vec::new(),
            command_preview: Some(preview),
            raw_output: None,
            truncated: false,
        },
        Ok(out) => {
            if out.canceled || out.timed_out {
                return CheckRunResult {
                    id: "deslop-please".to_owned(),
                    name: "deslop-please（宏观架构门禁）".to_owned(),
                    layer: GovernanceLayer::L2,
                    tier: GateTier::Quick,
                    status: GateStatus::Blocked,
                    failure_kind: Some(if out.canceled { FailureKind::Canceled } else { FailureKind::Timeout }),
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: if out.canceled {
                        "已取消".to_owned()
                    } else {
                        "deslop-please 执行超时（>25s）".to_owned()
                    },
                    diagnostics: Vec::new(),
                    command_preview: Some(preview),
                    raw_output: format_redacted_raw_output(&out.stdout, &out.stderr),
                    truncated: out.truncated,
                };
            }
            let combined = format!("{}\n{}", out.stdout, out.stderr);
            let mut diags = Vec::new();
            for line in combined.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(cap) = GENERIC_FILE_LINE_RE.captures(trimmed) {
                    diags.push(GovernanceDiagnostic {
                        tool_id: "deslop-please".to_owned(),
                        layer: GovernanceLayer::L2,
                        severity: DiagnosticSeverity::Error,
                        rule_id: extract_deslop_rule(trimmed),
                        file: Some(cap[1].replace('\\', "/")),
                        line: cap[2].parse().ok(),
                        column: cap.get(3).and_then(|m| m.as_str().parse().ok()),
                        message: truncate_msg(&cap[4], 200),
                    });
                } else if trimmed.contains("module-cycle")
                    || trimmed.contains("field-leak")
                    || trimmed.contains("shallow-module")
                    || trimmed.contains("tangle")
                    || trimmed.contains("time-in-test")
                {
                    diags.push(GovernanceDiagnostic {
                        tool_id: "deslop-please".to_owned(),
                        layer: GovernanceLayer::L2,
                        severity: DiagnosticSeverity::Error,
                        rule_id: extract_deslop_rule(trimmed),
                        file: None,
                        line: None,
                        column: None,
                        message: truncate_msg(trimmed, 200),
                    });
                }
                if diags.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                    break;
                }
            }
            let ok = out.success();
            CheckRunResult {
                id: "deslop-please".to_owned(),
                name: "deslop-please（宏观架构门禁）".to_owned(),
                layer: GovernanceLayer::L2,
                tier: GateTier::Quick,
                status: if ok { GateStatus::Pass } else { GateStatus::Fail },
                failure_kind: if ok { None } else { Some(FailureKind::CodeDefect) },
                exit_code: out.exit_code,
                duration_ms: out.duration_ms,
                summary: if ok {
                    "宏观架构检查通过（无模块纠缠/字段泄露/浅模块违规）".to_owned()
                } else {
                    format!("发现 {} 处架构结构违规", diags.len().max(1))
                },
                diagnostics: diags,
                command_preview: Some(preview),
                raw_output: format_redacted_raw_output(&out.stdout, &out.stderr),
                truncated: out.truncated,
            }
        }
    }
}

fn extract_deslop_rule(line: &str) -> Option<String> {
    for rule in [
        "module-cycle",
        "tangle",
        "field-leak",
        "shallow-module",
        "time-in-test",
    ] {
        if line.contains(rule) {
            return Some(rule.to_owned());
        }
    }
    None
}

fn run_biome(
    worktree: &Path,
    profile: &DetectedRepoProfile,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    let exe = if doctor_says_missing(doctor, "biome") {
        None
    } else {
        find_executable(&["biome.cmd", "biome.exe", "biome"], &profile.local_bin_dirs)
    };
    let Some(exe) = exe else {
        return not_run_check(
            "biome",
            "Biome（TS/JS 静态检查）",
            GovernanceLayer::L3,
            GateTier::Quick,
            "npm install -D @biomejs/biome",
        );
    };
    let run_dir = profile
        .biome_cwd
        .as_deref()
        .map(|sub| worktree.join(sub))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| worktree.to_path_buf());
    let mut spec = RunSpec::new(
        exe,
        vec!["check".to_owned(), "--reporter=json".to_owned(), ".".to_owned()],
        run_dir,
    );
    spec.timeout = Duration::from_secs(20);
    run_generic_linter(
        "biome",
        "Biome（TS/JS 静态检查）",
        GovernanceLayer::L3,
        GateTier::Quick,
        "biome check --reporter=json .",
        &spec,
        is_canceled,
        parse_biome_json,
    )
}

fn run_eslint(
    worktree: &Path,
    profile: &DetectedRepoProfile,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    let exe = if doctor_says_missing(doctor, "eslint") {
        None
    } else {
        find_executable(&["eslint.cmd", "eslint.exe", "eslint"], &profile.local_bin_dirs)
    };
    let Some(exe) = exe else {
        return not_run_check(
            "eslint",
            "ESLint（JS/TS 静态检查）",
            GovernanceLayer::L3,
            GateTier::Quick,
            "npm ci",
        );
    };
    // Let the repository's own `eslint.config.*` / `.eslintignore` govern ignores instead of
    // passing hardcoded subdirectories (which crashes ESLint v9 with exit 2 when ignored).
    let run_dir = profile
        .eslint_cwd
        .as_deref()
        .map(|sub| worktree.join(sub))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| worktree.to_path_buf());
    let args = vec![
        "-f".to_owned(),
        "json".to_owned(),
        "--no-warn-ignored".to_owned(),
        ".".to_owned(),
    ];
    let preview = "eslint -f json --no-warn-ignored .".to_owned();
    let mut spec = RunSpec::new(exe, args, run_dir);
    spec.timeout = Duration::from_secs(30);
    run_generic_linter(
        "eslint",
        "ESLint（JS/TS 静态检查）",
        GovernanceLayer::L3,
        GateTier::Quick,
        &preview,
        &spec,
        is_canceled,
        parse_eslint_json,
    )
}

fn run_ruff(
    worktree: &Path,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    let exe = if doctor_says_missing(doctor, "ruff") {
        None
    } else {
        find_executable(&["ruff.exe", "ruff"], &[])
    };
    let Some(exe) = exe else {
        return not_run_check(
            "ruff",
            "Ruff（Python 静态检查）",
            GovernanceLayer::L3,
            GateTier::Quick,
            "winget install astral-sh.ruff",
        );
    };
    let mut spec = RunSpec::new(
        exe,
        vec![
            "check".to_owned(),
            "--output-format".to_owned(),
            "json".to_owned(),
            ".".to_owned(),
        ],
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(20);
    run_generic_linter(
        "ruff",
        "Ruff（Python 静态检查）",
        GovernanceLayer::L3,
        GateTier::Quick,
        "ruff check --output-format json .",
        &spec,
        is_canceled,
        parse_ruff_json,
    )
}

fn run_tsc(
    worktree: &Path,
    profile: &DetectedRepoProfile,
    tsconfig_rel: &str,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    let exe = if doctor_says_missing(doctor, "tsc") {
        None
    } else {
        find_executable(&["tsc.cmd", "tsc.exe", "tsc"], &profile.local_bin_dirs)
    };
    let Some(exe) = exe else {
        return not_run_check(
            "tsc",
            "TypeScript 类型检查 (tsc)",
            GovernanceLayer::L3,
            GateTier::PreCommit,
            "npm ci",
        );
    };
    let args = vec![
        "-p".to_owned(),
        tsconfig_rel.to_owned(),
        "--noEmit".to_owned(),
        "--pretty".to_owned(),
        "false".to_owned(),
    ];
    let preview = format!("tsc -p {tsconfig_rel} --noEmit");
    let mut spec = RunSpec::new(exe, args, worktree.to_path_buf());
    spec.timeout = Duration::from_secs(45);
    run_generic_linter(
        "tsc",
        "TypeScript 类型检查 (tsc)",
        GovernanceLayer::L3,
        GateTier::PreCommit,
        &preview,
        &spec,
        is_canceled,
        parse_tsc_lines,
    )
}

fn run_clippy(
    worktree: &Path,
    profile: &DetectedRepoProfile,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    // Strictly respect Doctor's component probe: when `cargo` exists but `cargo-clippy`
    // is NOT installed on this toolchain, emit honest `NotRun` instead of a false `Fail`!
    if doctor_says_missing(doctor, "clippy") {
        return not_run_check(
            "clippy",
            "Cargo Clippy（Rust 静态门禁）",
            GovernanceLayer::L3,
            GateTier::PreCommit,
            "rustup component add clippy",
        );
    }
    let Some(exe) = find_executable(&["cargo.exe", "cargo"], &[]) else {
        return not_run_check(
            "clippy",
            "Cargo Clippy（Rust 静态门禁）",
            GovernanceLayer::L3,
            GateTier::PreCommit,
            "rustup component add clippy",
        );
    };
    // Double-check clippy subcommand availability even if called without a fresh doctor probe.
    let mut probe = RunSpec::new(
        exe.clone(),
        vec!["clippy".to_owned(), "--version".to_owned()],
        worktree.to_path_buf(),
    );
    probe.timeout = Duration::from_secs(4);
    if !run_command(&probe, is_canceled).is_ok_and(|o| o.success()) {
        return not_run_check(
            "clippy",
            "Cargo Clippy（Rust 静态门禁）",
            GovernanceLayer::L3,
            GateTier::PreCommit,
            "rustup component add clippy",
        );
    }

    let mut args = vec!["clippy".to_owned()];
    if profile.cargo_is_workspace && !profile.cargo_has_default_members {
        args.push("--workspace".to_owned());
    }
    args.extend([
        "--message-format=json".to_owned(),
        "-j".to_owned(),
        "2".to_owned(),
    ]);
    let preview = format!("cargo {}", args.join(" "));
    let mut spec = RunSpec::new(exe, args, worktree.to_path_buf());
    spec.timeout = Duration::from_secs(120);
    spec.max_output_bytes = 1024 * 1024;
    let _cargo_guard = attach_safe_cargo_target_dir(&mut spec, worktree);
    run_generic_linter(
        "clippy",
        "Cargo Clippy（Rust 静态门禁）",
        GovernanceLayer::L3,
        GateTier::PreCommit,
        &preview,
        &spec,
        is_canceled,
        parse_cargo_json,
    )
}

fn build_vitest_args(tier: GateTier, changes: &GitChangeSnapshot) -> Vec<String> {
    let mut args = vec!["run".to_owned()];
    // Only pass `--changed` when Git has a valid HEAD commit; unborn repos have no HEAD to diff against.
    if tier != GateTier::Full && changes.is_git && changes.head_sha.is_some() {
        args.push("--changed".to_owned());
    }
    args
}

fn run_js_tests(
    worktree: &Path,
    profile: &DetectedRepoProfile,
    tier: GateTier,
    changes: &GitChangeSnapshot,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> Option<CheckRunResult> {
    if profile.has_vitest {
        let exe = if doctor_says_missing(doctor, "project-tests-vitest") {
            None
        } else {
            find_executable(&["vitest.cmd", "vitest.exe", "vitest"], &profile.local_bin_dirs)
        };
        let Some(exe) = exe else {
            return Some(not_run_check(
                "project-tests-vitest",
                "Vitest（增量单元测试）",
                GovernanceLayer::L4,
                GateTier::PreCommit,
                "npm ci",
            ));
        };
        let args = build_vitest_args(tier, changes);
        let preview = format!("vitest {}", args.join(" "));
        let run_dir = profile
            .vitest_cwd
            .as_deref()
            .map(|sub| worktree.join(sub))
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| worktree.to_path_buf());
        let mut spec = RunSpec::new(exe, args, run_dir);
        spec.timeout = Duration::from_secs(120);
        return Some(run_generic_linter(
            "project-tests-vitest",
            "Vitest（增量单元测试）",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            &preview,
            &spec,
            is_canceled,
            parse_line_diagnostics,
        ));
    }

    let script_name = profile.test_script_name.as_deref()?;
    let npm = if doctor_says_missing(doctor, "project-tests-npm") {
        None
    } else {
        find_executable(&["npm.cmd", "npm.exe", "npm"], &[])
    };
    let Some(npm) = npm else {
        return Some(not_run_check(
            "project-tests-npm",
            "项目测试套件 (npm)",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            "安装 Node.js >= 22",
        ));
    };
    let preview = format!("npm run {script_name}");
    let mut spec = RunSpec::new(
        npm,
        vec!["run".to_owned(), script_name.to_owned()],
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(120);
    Some(run_generic_linter(
        "project-tests-npm",
        "项目测试套件 (npm)",
        GovernanceLayer::L4,
        GateTier::PreCommit,
        &preview,
        &spec,
        is_canceled,
        parse_line_diagnostics,
    ))
}

fn run_rust_tests(
    worktree: &Path,
    profile: &DetectedRepoProfile,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    if doctor_says_missing(doctor, "project-tests-rust") {
        return not_run_check(
            "project-tests-rust",
            "Cargo Test（Rust 单元测试）",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            "安装 Rustup 工具链",
        );
    }
    if let Some(nextest) = find_executable(&["cargo-nextest.exe", "cargo-nextest"], &[]) {
        let mut args = vec!["nextest".to_owned(), "run".to_owned()];
        if profile.cargo_is_workspace && !profile.cargo_has_default_members {
            args.push("--workspace".to_owned());
        }
        args.extend(["-j".to_owned(), "2".to_owned()]);
        let preview = format!("cargo-nextest {}", args.join(" "));
        let mut spec = RunSpec::new(nextest, args, worktree.to_path_buf());
        spec.timeout = Duration::from_secs(300);
        let _cargo_guard = attach_safe_cargo_target_dir(&mut spec, worktree);
        return run_generic_linter(
            "project-tests-rust",
            "Cargo Nextest（Rust 单元测试）",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            &preview,
            &spec,
            is_canceled,
            parse_line_diagnostics,
        );
    }

    let Some(cargo) = find_executable(&["cargo.exe", "cargo"], &[]) else {
        return not_run_check(
            "project-tests-rust",
            "Cargo Test（Rust 单元测试）",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            "安装 Rustup 工具链",
        );
    };
    let mut args = vec!["test".to_owned()];
    if profile.cargo_is_workspace && !profile.cargo_has_default_members {
        args.push("--workspace".to_owned());
    }
    args.extend(["-j".to_owned(), "2".to_owned()]);
    let preview = format!("cargo {}", args.join(" "));
    let mut spec = RunSpec::new(cargo, args, worktree.to_path_buf());
    spec.timeout = Duration::from_secs(300);
    let _cargo_guard = attach_safe_cargo_target_dir(&mut spec, worktree);
    run_generic_linter(
        "project-tests-rust",
        "Cargo Test（Rust 单元测试）",
        GovernanceLayer::L4,
        GateTier::PreCommit,
        &preview,
        &spec,
        is_canceled,
        parse_line_diagnostics,
    )
}

fn run_python_tests(
    worktree: &Path,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    if doctor_says_missing(doctor, "project-tests-python") {
        return not_run_check(
            "project-tests-python",
            "Pytest / Python Unittest",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            "pip install pytest",
        );
    }
    if let Some(pytest) = find_executable(&["pytest.exe", "pytest"], &[]) {
        let mut spec = RunSpec::new(pytest, vec!["-q".to_owned()], worktree.to_path_buf());
        spec.timeout = Duration::from_secs(90);
        return run_generic_linter(
            "project-tests-python",
            "Pytest 单元测试",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            "pytest -q",
            &spec,
            is_canceled,
            parse_line_diagnostics,
        );
    }
    if let Some(py) = find_executable(&["py.exe", "python.exe", "python3"], &[]) {
        let mut spec = RunSpec::new(
            py,
            vec!["-m".to_owned(), "unittest".to_owned(), "discover".to_owned()],
            worktree.to_path_buf(),
        );
        spec.timeout = Duration::from_secs(90);
        return run_generic_linter(
            "project-tests-python",
            "Python Unittest",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            "python -m unittest discover",
            &spec,
            is_canceled,
            parse_line_diagnostics,
        );
    }
    not_run_check(
        "project-tests-python",
        "Pytest / Python Unittest",
        GovernanceLayer::L4,
        GateTier::PreCommit,
        "pip install pytest",
    )
}

fn run_knip(
    worktree: &Path,
    profile: &DetectedRepoProfile,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    let Some(exe) = find_executable(&["knip.cmd", "knip.exe", "knip"], &profile.local_bin_dirs)
    else {
        return not_run_check(
            "knip",
            "Knip（TS/JS 死代码与未用依赖）",
            GovernanceLayer::L3,
            GateTier::Full,
            "npm install -D knip",
        );
    };
    let mut spec = RunSpec::new(
        exe,
        vec!["--reporter".to_owned(), "json".to_owned()],
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(60);
    run_generic_linter(
        "knip",
        "Knip（TS/JS 死代码与未用依赖）",
        GovernanceLayer::L3,
        GateTier::Full,
        "knip --reporter json",
        &spec,
        is_canceled,
        parse_knip_json,
    )
}

fn run_cargo_machete(worktree: &Path, is_canceled: &(dyn Fn() -> bool + Sync)) -> CheckRunResult {
    let Some(exe) = find_executable(&["cargo-machete.exe", "cargo-machete"], &[]) else {
        return not_run_check(
            "cargo-machete",
            "cargo-machete（Rust 冗余依赖扫描）",
            GovernanceLayer::L3,
            GateTier::Full,
            "cargo install cargo-machete",
        );
    };
    let mut spec = RunSpec::new(exe, Vec::new(), worktree.to_path_buf());
    spec.timeout = Duration::from_secs(45);
    run_generic_linter(
        "cargo-machete",
        "cargo-machete（Rust 冗余依赖扫描）",
        GovernanceLayer::L3,
        GateTier::Full,
        "cargo-machete",
        &spec,
        is_canceled,
        parse_cargo_machete,
    )
}

fn run_cargo_deny(worktree: &Path, is_canceled: &(dyn Fn() -> bool + Sync)) -> CheckRunResult {
    let Some(exe) = find_executable(&["cargo-deny.exe", "cargo-deny"], &[]) else {
        return not_run_check(
            "cargo-deny",
            "cargo-deny（Rust 供应链漏洞与协议审计）",
            GovernanceLayer::L5,
            GateTier::Full,
            "cargo install --locked cargo-deny",
        );
    };
    let mut spec = RunSpec::new(
        exe,
        vec![
            "--format".to_owned(),
            "json".to_owned(),
            "check".to_owned(),
        ],
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(90);
    run_generic_linter(
        "cargo-deny",
        "cargo-deny（Rust 供应链漏洞与协议审计）",
        GovernanceLayer::L5,
        GateTier::Full,
        "cargo-deny --format json check",
        &spec,
        is_canceled,
        parse_cargo_deny_json,
    )
}

fn run_trivy(worktree: &Path, is_canceled: &(dyn Fn() -> bool + Sync)) -> CheckRunResult {
    let Some(exe) = find_executable(&["trivy.exe", "trivy"], &[]) else {
        return not_run_check(
            "trivy",
            "Trivy（全栈依赖漏洞与配置审计）",
            GovernanceLayer::L5,
            GateTier::Full,
            "winget install AquaSecurity.Trivy",
        );
    };
    let mut spec = RunSpec::new(
        exe,
        vec![
            "fs".to_owned(),
            "--format".to_owned(),
            "json".to_owned(),
            "--scanners".to_owned(),
            "vuln,misconfig".to_owned(),
            "--severity".to_owned(),
            "HIGH,CRITICAL".to_owned(),
            "--exit-code".to_owned(),
            "1".to_owned(),
            "--quiet".to_owned(),
            ".".to_owned(),
        ],
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(90);
    spec.max_output_bytes = 2 * 1024 * 1024;
    run_generic_linter(
        "trivy",
        "Trivy（全栈依赖漏洞与配置审计）",
        GovernanceLayer::L5,
        GateTier::Full,
        "trivy fs --format json --scanners vuln,misconfig --severity HIGH,CRITICAL --exit-code 1 .",
        &spec,
        is_canceled,
        parse_trivy_json,
    )
}

fn run_playwright(
    worktree: &Path,
    profile: &DetectedRepoProfile,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    if doctor_says_missing(doctor, "playwright") {
        return not_run_check(
            "playwright",
            "Playwright（端到端界面回归）",
            GovernanceLayer::L4,
            GateTier::Full,
            "npx playwright install",
        );
    }
    let run_dir = profile
        .playwright_cwd
        .as_deref()
        .map(|sub| worktree.join(sub))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| worktree.to_path_buf());
    if let Some(script) = profile.playwright_script_name.as_deref() {
        let Some(npm) = find_executable(&["npm.cmd", "npm.exe", "npm"], &[]) else {
            return not_run_check(
                "playwright",
                "Playwright（端到端界面回归）",
                GovernanceLayer::L4,
                GateTier::Full,
                "npx playwright install",
            );
        };
        let preview = format!("npm run {script}");
        let mut spec = RunSpec::new(
            npm,
            vec!["run".to_owned(), script.to_owned()],
            run_dir,
        );
        spec.timeout = Duration::from_secs(180);
        return run_generic_linter(
            "playwright",
            "Playwright（端到端界面回归）",
            GovernanceLayer::L4,
            GateTier::Full,
            &preview,
            &spec,
            is_canceled,
            parse_line_diagnostics,
        );
    }

    let Some(exe) = find_executable(
        &["playwright.cmd", "playwright.exe", "playwright"],
        &profile.local_bin_dirs,
    ) else {
        return not_run_check(
            "playwright",
            "Playwright（端到端界面回归）",
            GovernanceLayer::L4,
            GateTier::Full,
            "npx playwright install",
        );
    };
    let mut spec = RunSpec::new(
        exe,
        vec!["test".to_owned(), "--reporter=line".to_owned()],
        run_dir,
    );
    spec.timeout = Duration::from_secs(180);
    run_generic_linter(
        "playwright",
        "Playwright（端到端界面回归）",
        GovernanceLayer::L4,
        GateTier::Full,
        "playwright test --reporter=line",
        &spec,
        is_canceled,
        parse_line_diagnostics,
    )
}

type ParserFn = fn(&str, &str, &str, GovernanceLayer, &Path) -> Vec<GovernanceDiagnostic>;

#[allow(clippy::too_many_arguments)]
fn run_generic_linter(
    id: &str,
    name: &str,
    layer: GovernanceLayer,
    tier: GateTier,
    preview: &str,
    spec: &RunSpec,
    is_canceled: &(dyn Fn() -> bool + Sync),
    parser: ParserFn,
) -> CheckRunResult {
    match run_command(spec, is_canceled) {
        Err(code) => CheckRunResult {
            id: id.to_owned(),
            name: name.to_owned(),
            layer,
            tier,
            status: GateStatus::Blocked,
            failure_kind: Some(FailureKind::EnvironmentBlocked),
            exit_code: None,
            duration_ms: 0,
            summary: format!("命令启动失败：{code}"),
            diagnostics: Vec::new(),
            command_preview: Some(preview.to_owned()),
            raw_output: None,
            truncated: false,
        },
        Ok(out) => {
            if out.canceled || out.timed_out {
                return CheckRunResult {
                    id: id.to_owned(),
                    name: name.to_owned(),
                    layer,
                    tier,
                    status: GateStatus::Blocked,
                    failure_kind: Some(if out.canceled {
                        FailureKind::Canceled
                    } else {
                        FailureKind::Timeout
                    }),
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: if out.canceled {
                        "已被新的体检请求取消".to_owned()
                    } else {
                        format!("执行超时（>{}s）", spec.timeout.as_secs())
                    },
                    diagnostics: Vec::new(),
                    command_preview: Some(preview.to_owned()),
                    raw_output: format_redacted_raw_output(&out.stdout, &out.stderr),
                    truncated: out.truncated,
                };
            }
            let mut diags = parser(&out.stdout, &out.stderr, id, layer, &spec.cwd);
            let total = diags.len();
            let truncated = out.truncated || total > MAX_DIAGNOSTICS_PER_CHECK;
            diags.truncate(MAX_DIAGNOSTICS_PER_CHECK);

            let ok = out.success();
            let env_blocked = !ok && is_host_environment_policy_block(&out.stdout, &out.stderr);
            let failure_kind = if ok {
                None
            } else if env_blocked {
                Some(FailureKind::EnvironmentBlocked)
            } else {
                Some(FailureKind::CodeDefect)
            };
            let summary = if ok {
                if total == 0 {
                    "检查通过（退出码 0）".to_owned()
                } else {
                    format!("检查通过（退出码 0，附 {total} 条提示）")
                }
            } else if env_blocked {
                let tail = redact_secret_patterns(&extract_failure_headline(&out.stdout, &out.stderr));
                format!("本机环境受限（非代码缺陷）：{tail}，完整回归以 GitHub Actions 为准")
            } else if total > 0 {
                format!("检查未通过（退出码 {:?}，定位 {total} 项问题）", out.exit_code.unwrap_or(1))
            } else {
                let tail = redact_secret_patterns(&extract_failure_headline(&out.stdout, &out.stderr));
                format!("检查未通过（退出码 {}）：{tail}", out.exit_code.unwrap_or(1))
            };
            CheckRunResult {
                id: id.to_owned(),
                name: name.to_owned(),
                layer,
                tier,
                status: if ok { GateStatus::Pass } else { GateStatus::Fail },
                failure_kind,
                exit_code: out.exit_code,
                duration_ms: out.duration_ms,
                summary,
                diagnostics: diags,
                command_preview: Some(preview.to_owned()),
                raw_output: format_redacted_raw_output(&out.stdout, &out.stderr),
                truncated,
            }
        }
    }
}

fn line_has_ps_policy_marker(line: &str) -> bool {
    line.contains("about_Execution_Policies")
        || line.contains("PSSecurityException")
        || line.contains("UnauthorizedAccess")
        || line.contains("running scripts is disabled")
        || line.contains("禁止运行脚本")
        || (line.contains("无法加载文件") && line.contains("数字签名"))
}

fn is_host_environment_policy_block(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout}\n{stderr}");
    if !combined.lines().any(line_has_ps_policy_marker) {
        return false;
    }

    // Split `node:test` failure blocks (`✖ ` or `not ok `) so multi-line AssertionError
    // caused by a PowerShell execution-policy stderr on a later line is properly recognized
    // as EnvironmentBlocked, while a genuinely unrelated AssertionError in another test
    // block still surfaces as CodeDefect.
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in combined.lines() {
        let trimmed = line.trim();
        let is_test_header = trimmed.starts_with("✖ ")
            || trimmed.starts_with("not ok ")
            || trimmed.starts_with("✔ ")
            || trimmed.starts_with("ok ")
            || trimmed.starts_with("ℹ ")
            || trimmed.starts_with("# ");
        if is_test_header && !current.is_empty() {
            blocks.push(std::mem::take(&mut current));
        }
        current.push(trimmed);
    }
    if !current.is_empty() {
        blocks.push(current);
    }

    let failure_blocks: Vec<&Vec<&str>> = blocks
        .iter()
        .filter(|blk| {
            blk.first()
                .is_some_and(|h| h.starts_with("✖ ") || h.starts_with("not ok "))
        })
        .collect();

    if !failure_blocks.is_empty() {
        let mut saw_policy_block = false;
        for blk in failure_blocks {
            let blk_has_policy = blk.iter().any(|l| line_has_ps_policy_marker(l));
            let blk_has_assertion = blk.iter().any(|l| l.starts_with("AssertionError"));
            if blk_has_policy {
                saw_policy_block = true;
            } else if blk_has_assertion {
                // Separate test block failed with an assertion unrelated to execution policy.
                return false;
            }
        }
        return saw_policy_block;
    }

    true
}

fn extract_failure_headline(stdout: &str, stderr: &str) -> String {
    let stdout_lines: Vec<&str> = stdout.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let stderr_lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let combined: Vec<&str> = stdout_lines.iter().chain(stderr_lines.iter()).copied().collect();
    if combined.is_empty() {
        return "命令返回非零退出码".to_owned();
    }
    let fail_count = combined.iter().find_map(|line| {
        let rest = line.strip_prefix("ℹ fail ").or_else(|| line.strip_prefix("# fail "))?;
        rest.trim().parse::<usize>().ok().filter(|n| *n > 0)
    });
    let ps_policy = combined.iter().any(|l| {
        l.contains("about_Execution_Policies")
            || l.contains("PSSecurityException")
            || l.contains("running scripts is disabled")
            || l.contains("禁止运行脚本")
            || (l.contains("无法加载文件") && l.contains("数字签名"))
    });
    if ps_policy {
        return match fail_count {
            Some(n) => format!("{n} 项测试未通过（本机 PowerShell 执行策略禁止运行未签名脚本）"),
            None => "本机 PowerShell 执行策略禁止运行未签名脚本".to_owned(),
        };
    }
    // Tier 1: explicit test-case failures (prefer stdout test names over generic stderr `error: test failed`)
    let specific_fail = combined.iter().find(|line| {
        if let Some(rest) = line.strip_prefix("✖ ") {
            !rest.starts_with("failing tests")
        } else {
            line.starts_with("not ok ")
                || line.starts_with("FAIL ")
                || line.starts_with("AssertionError")
                || (line.starts_with("test ") && line.ends_with("FAILED"))
        }
    });
    if let Some(hit) = specific_fail {
        let cleaned = truncate_msg(hit, 120);
        return match fail_count {
            Some(n) => format!("{n} 项失败 · {cleaned}"),
            None => cleaned,
        };
    }
    // Tier 2: compiler / runtime errors
    let generic_err = stderr_lines.iter().chain(stdout_lines.iter()).find(|line| {
        line.starts_with("Error:")
            || line.starts_with("error[E")
            || line.starts_with("error:")
    });
    if let Some(hit) = generic_err {
        let cleaned = truncate_msg(hit, 120);
        return match fail_count {
            Some(n) => format!("{n} 项失败 · {cleaned}"),
            None => cleaned,
        };
    }
    if let Some(n) = fail_count {
        return format!("{n} 项测试未通过");
    }
    stderr_lines
        .iter()
        .chain(stdout_lines.iter())
        .rev()
        .find(|line| {
            line.chars()
                .any(|ch| ch.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&ch))
                && !line.starts_with("✔ ")
                && !line.starts_with("ok ")
        })
        .map(|l| truncate_msg(l, 140))
        .unwrap_or_else(|| "命令返回非零退出码".to_owned())
}

fn rel_from_cwd(cwd: &Path, raw: &str) -> String {
    let p = Path::new(raw);
    if let Ok(rel) = p.strip_prefix(cwd) {
        return rel.to_string_lossy().replace('\\', "/");
    }
    raw.replace('\\', "/")
}

fn parse_biome_json(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let Ok(root) = serde_json::from_str::<Value>(stdout) else {
        return parse_line_diagnostics(stdout, stderr, tool_id, layer, cwd);
    };
    let Some(items) = root.get("diagnostics").and_then(Value::as_array) else {
        return parse_line_diagnostics(stdout, stderr, tool_id, layer, cwd);
    };
    let mut out = Vec::new();
    for item in items.iter().take(MAX_DIAGNOSTICS_PER_CHECK) {
        let sev = match item.get("severity").and_then(Value::as_str).unwrap_or("error") {
            "warning" => DiagnosticSeverity::Warning,
            "information" | "hint" => DiagnosticSeverity::Info,
            _ => DiagnosticSeverity::Error,
        };
        let rule_id = item
            .get("category")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let file = item
            .pointer("/location/path/file")
            .or_else(|| item.pointer("/location/path"))
            .and_then(Value::as_str)
            .map(|p| rel_from_cwd(cwd, p));
        let line = item
            .pointer("/location/start/line")
            .and_then(Value::as_u64)
            .map(|n| n as u32);
        let column = item
            .pointer("/location/start/column")
            .and_then(Value::as_u64)
            .map(|n| n as u32);
        let msg = item
            .get("description")
            .and_then(Value::as_str)
            .or_else(|| item.get("message").and_then(Value::as_str))
            .or_else(|| {
                item.get("message")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("Biome 静态检查问题");
        out.push(GovernanceDiagnostic {
            tool_id: tool_id.to_owned(),
            layer,
            severity: sev,
            rule_id,
            file,
            line,
            column,
            message: truncate_msg(msg, 200),
        });
    }
    out
}

fn parse_eslint_json(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let Ok(Value::Array(files)) = serde_json::from_str::<Value>(stdout) else {
        return parse_line_diagnostics(stdout, stderr, tool_id, layer, cwd);
    };
    let mut out = Vec::new();
    for file_obj in files {
        let file_path = file_obj
            .get("filePath")
            .and_then(Value::as_str)
            .map(|p| rel_from_cwd(cwd, p));
        let Some(messages) = file_obj.get("messages").and_then(Value::as_array) else {
            continue;
        };
        for m in messages {
            let sev = match m.get("severity").and_then(Value::as_u64).unwrap_or(1) {
                2 => DiagnosticSeverity::Error,
                _ => DiagnosticSeverity::Warning,
            };
            out.push(GovernanceDiagnostic {
                tool_id: tool_id.to_owned(),
                layer,
                severity: sev,
                rule_id: m.get("ruleId").and_then(Value::as_str).map(str::to_owned),
                file: file_path.clone(),
                line: m.get("line").and_then(Value::as_u64).map(|n| n as u32),
                column: m.get("column").and_then(Value::as_u64).map(|n| n as u32),
                message: truncate_msg(m.get("message").and_then(Value::as_str).unwrap_or(""), 200),
            });
            if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                return out;
            }
        }
    }
    out
}

fn parse_ruff_json(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(stdout) else {
        return parse_line_diagnostics(stdout, stderr, tool_id, layer, cwd);
    };
    let mut out = Vec::new();
    for item in items.iter().take(MAX_DIAGNOSTICS_PER_CHECK) {
        out.push(GovernanceDiagnostic {
            tool_id: tool_id.to_owned(),
            layer,
            severity: DiagnosticSeverity::Error,
            rule_id: item.get("code").and_then(Value::as_str).map(str::to_owned),
            file: item
                .get("filename")
                .and_then(Value::as_str)
                .map(|p| rel_from_cwd(cwd, p)),
            line: item
                .pointer("/location/row")
                .and_then(Value::as_u64)
                .map(|n| n as u32),
            column: item
                .pointer("/location/column")
                .and_then(Value::as_u64)
                .map(|n| n as u32),
            message: truncate_msg(item.get("message").and_then(Value::as_str).unwrap_or(""), 200),
        });
    }
    out
}

fn parse_tsc_lines(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let mut out = Vec::new();
    for line in stdout.lines().chain(stderr.lines()) {
        if let Some(cap) = TSC_LINE_RE.captures(line.trim()) {
            let sev = if &cap[4] == "error" {
                DiagnosticSeverity::Error
            } else {
                DiagnosticSeverity::Warning
            };
            out.push(GovernanceDiagnostic {
                tool_id: tool_id.to_owned(),
                layer,
                severity: sev,
                rule_id: Some(cap[5].to_owned()),
                file: Some(rel_from_cwd(cwd, &cap[1])),
                line: cap[2].parse().ok(),
                column: cap[3].parse().ok(),
                message: truncate_msg(&cap[6], 200),
            });
            if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                break;
            }
        }
    }
    out
}

fn parse_cargo_json(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("reason").and_then(Value::as_str) != Some("compiler-message") {
            continue;
        }
        let Some(msg) = v.get("message") else {
            continue;
        };
        let level = msg.get("level").and_then(Value::as_str).unwrap_or("");
        let sev = match level {
            "error" => DiagnosticSeverity::Error,
            "warning" => DiagnosticSeverity::Warning,
            _ => continue,
        };
        let primary_span = msg
            .get("spans")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .find(|s| s.get("is_primary").and_then(Value::as_bool) == Some(true))
                    .or_else(|| arr.first())
            });
        out.push(GovernanceDiagnostic {
            tool_id: tool_id.to_owned(),
            layer,
            severity: sev,
            rule_id: msg
                .pointer("/code/code")
                .and_then(Value::as_str)
                .map(str::to_owned),
            file: primary_span
                .and_then(|s| s.get("file_name"))
                .and_then(Value::as_str)
                .map(|p| rel_from_cwd(cwd, p)),
            line: primary_span
                .and_then(|s| s.get("line_start"))
                .and_then(Value::as_u64)
                .map(|n| n as u32),
            column: primary_span
                .and_then(|s| s.get("column_start"))
                .and_then(Value::as_u64)
                .map(|n| n as u32),
            message: truncate_msg(msg.get("message").and_then(Value::as_str).unwrap_or(""), 200),
        });
        if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
            break;
        }
    }
    if out.is_empty() && !stderr.trim().is_empty() {
        return parse_line_diagnostics(stdout, stderr, tool_id, layer, cwd);
    }
    out
}

fn parse_knip_json(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let Ok(root) = serde_json::from_str::<Value>(stdout) else {
        return parse_line_diagnostics(stdout, stderr, tool_id, layer, cwd);
    };
    let mut out = Vec::new();
    if let Some(files) = root.get("files").and_then(Value::as_array) {
        for f in files {
            if let Some(rel) = f.as_str() {
                out.push(GovernanceDiagnostic {
                    tool_id: tool_id.to_owned(),
                    layer,
                    severity: DiagnosticSeverity::Warning,
                    rule_id: Some("unused-file".to_owned()),
                    file: Some(rel_from_cwd(cwd, rel)),
                    line: None,
                    column: None,
                    message: "未被任何入口引用的文件".to_owned(),
                });
                if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                    return out;
                }
            }
        }
    }
    if let Some(issues) = root.get("issues").and_then(Value::as_array) {
        for issue in issues {
            let file = issue
                .get("file")
                .and_then(Value::as_str)
                .map(|p| rel_from_cwd(cwd, p));
            for (field, rule, label) in [
                ("dependencies", "unused-dependency", "未使用依赖"),
                ("devDependencies", "unused-dev-dependency", "未使用开发依赖"),
                ("exports", "unused-export", "未引用导出"),
                ("types", "unused-type", "未引用类型导出"),
                ("unlisted", "unlisted-dependency", "未在 package.json 声明的依赖"),
            ] {
                if let Some(arr) = issue.get(field).and_then(Value::as_array) {
                    for entry in arr {
                        let name = entry
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown");
                        let line = entry.get("line").and_then(Value::as_u64).map(|n| n as u32);
                        let col = entry.get("col").and_then(Value::as_u64).map(|n| n as u32);
                        out.push(GovernanceDiagnostic {
                            tool_id: tool_id.to_owned(),
                            layer,
                            severity: DiagnosticSeverity::Warning,
                            rule_id: Some(rule.to_owned()),
                            file: file.clone(),
                            line,
                            column: col,
                            message: format!("{label} `{name}`"),
                        });
                        if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                            return out;
                        }
                    }
                }
            }
        }
    }
    out
}

fn parse_cargo_machete(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let mut out = Vec::new();
    let mut current_manifest: Option<String> = None;
    for raw in stdout.lines().chain(stderr.lines()) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((_, rhs)) = trimmed.split_once(" -- ") {
            let path = rhs.trim_end_matches(':').trim();
            current_manifest = Some(rel_from_cwd(cwd, path));
            continue;
        }
        if (raw.starts_with("        ") || raw.starts_with('\t') || raw.starts_with("    "))
            && current_manifest.is_some()
        {
            let dep = trimmed.trim_start_matches('-').trim();
            if !dep.is_empty() && !dep.contains(' ') {
                out.push(GovernanceDiagnostic {
                    tool_id: tool_id.to_owned(),
                    layer,
                    severity: DiagnosticSeverity::Warning,
                    rule_id: Some("unused-dependency".to_owned()),
                    file: current_manifest.clone(),
                    line: None,
                    column: None,
                    message: format!("Cargo.toml 中存在未使用的依赖 `{dep}`"),
                });
                if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                    break;
                }
            }
        }
    }
    out
}

fn parse_cargo_deny_json(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let mut out = Vec::new();
    for line in stdout.lines().chain(stderr.lines()) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) != Some("diagnostic") {
            continue;
        }
        let Some(fields) = v.get("fields") else {
            continue;
        };
        let sev = match fields.get("severity").and_then(Value::as_str).unwrap_or("") {
            "error" => DiagnosticSeverity::Error,
            "warning" => DiagnosticSeverity::Warning,
            _ => continue,
        };
        let code = fields
            .get("code")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let msg = fields
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("cargo-deny 供应链风险");
        out.push(GovernanceDiagnostic {
            tool_id: tool_id.to_owned(),
            layer,
            severity: sev,
            rule_id: code,
            file: Some("Cargo.lock".to_owned()),
            line: None,
            column: None,
            message: truncate_msg(msg, 200),
        });
        if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
            break;
        }
    }
    if out.is_empty() {
        return parse_line_diagnostics(stdout, stderr, tool_id, layer, cwd);
    }
    out
}

fn parse_trivy_json(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let Ok(root) = serde_json::from_str::<Value>(stdout) else {
        return parse_line_diagnostics(stdout, stderr, tool_id, layer, cwd);
    };
    let mut out = Vec::new();
    let Some(results) = root.get("Results").and_then(Value::as_array) else {
        return out;
    };
    for res in results {
        let target = res
            .get("Target")
            .and_then(Value::as_str)
            .map(|p| rel_from_cwd(cwd, p));
        if let Some(vulns) = res.get("Vulnerabilities").and_then(Value::as_array) {
            for v in vulns {
                let id = v
                    .get("VulnerabilityID")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let pkg = v.get("PkgName").and_then(Value::as_str).unwrap_or("pkg");
                let inst = v.get("InstalledVersion").and_then(Value::as_str).unwrap_or("");
                let fixed = v.get("FixedVersion").and_then(Value::as_str).unwrap_or("");
                let sev_str = v.get("Severity").and_then(Value::as_str).unwrap_or("HIGH");
                let title = v.get("Title").and_then(Value::as_str).unwrap_or("");
                let fix_part = if fixed.is_empty() {
                    String::new()
                } else {
                    format!(" -> 修复版 {fixed}")
                };
                out.push(GovernanceDiagnostic {
                    tool_id: tool_id.to_owned(),
                    layer,
                    severity: DiagnosticSeverity::Error,
                    rule_id: id,
                    file: target.clone(),
                    line: None,
                    column: None,
                    message: truncate_msg(&format!("[{sev_str}] {pkg}@{inst}{fix_part} {title}"), 200),
                });
                if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                    return out;
                }
            }
        }
        if let Some(misconfigs) = res.get("Misconfigurations").and_then(Value::as_array) {
            for m in misconfigs {
                let id = m.get("ID").and_then(Value::as_str).map(str::to_owned);
                let sev_str = m.get("Severity").and_then(Value::as_str).unwrap_or("HIGH");
                let title = m.get("Title").and_then(Value::as_str).unwrap_or("配置风险");
                out.push(GovernanceDiagnostic {
                    tool_id: tool_id.to_owned(),
                    layer,
                    severity: DiagnosticSeverity::Error,
                    rule_id: id,
                    file: target.clone(),
                    line: None,
                    column: None,
                    message: truncate_msg(&format!("[{sev_str}] {title}"), 200),
                });
                if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                    return out;
                }
            }
        }
    }
    out
}

fn parse_line_diagnostics(
    stdout: &str,
    stderr: &str,
    tool_id: &str,
    layer: GovernanceLayer,
    cwd: &Path,
) -> Vec<GovernanceDiagnostic> {
    let mut out = Vec::new();
    for line in stderr.lines().chain(stdout.lines()) {
        let trimmed = line.trim();
        if let Some(cap) = GENERIC_FILE_LINE_RE.captures(trimmed) {
            out.push(GovernanceDiagnostic {
                tool_id: tool_id.to_owned(),
                layer,
                severity: DiagnosticSeverity::Error,
                rule_id: None,
                file: Some(rel_from_cwd(cwd, &cap[1])),
                line: cap[2].parse().ok(),
                column: cap.get(3).and_then(|m| m.as_str().parse().ok()),
                message: truncate_msg(&cap[4], 200),
            });
            if out.len() >= MAX_DIAGNOSTICS_PER_CHECK {
                break;
            }
        }
    }
    out
}

pub struct ExecutionOutcome {
    pub checks: Vec<CheckRunResult>,
    pub protected_violations: Vec<ProtectedViolation>,
    pub coverage: CoverageSummary,
    pub overall_status: OverallStatus,
    pub verdict_label: String,
    pub fix_prompt: String,
}

fn untrusted_workspace_check(
    id: &str,
    name: &str,
    layer: GovernanceLayer,
    tier: GateTier,
) -> CheckRunResult {
    CheckRunResult {
        id: id.to_owned(),
        name: name.to_owned(),
        layer,
        tier,
        status: GateStatus::Blocked,
        failure_kind: Some(FailureKind::UntrustedWorkspace),
        exit_code: None,
        duration_ms: 0,
        summary: "工作区尚未信任：为防恶意仓库脚本或本地依赖自动执行，请先点击「信任此工作区」后再运行此检查。".to_owned(),
        diagnostics: Vec::new(),
        command_preview: None,
        raw_output: None,
        truncated: false,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn execute_tier_checks_with_progress(
    worktree: &Path,
    worktree_id: &str,
    tier: GateTier,
    changes: &GitChangeSnapshot,
    policy: &ProtectedPathsPolicy,
    visual_policy: &VisualGatePolicy,
    contract: Option<&TaskContract>,
    approvals: &[FileApproval],
    ignored_tools: &[String],
    doctor: &ToolchainDoctorReport,
    trusted: bool,
    is_canceled: &(dyn Fn() -> bool + Sync),
    on_progress: &(dyn Fn(&str, &str, &str, Option<&CheckRunResult>, usize, usize) + Sync),
) -> ExecutionOutcome {
    let profile = detect_repo_profile(worktree);
    let is_ignored = |id: &str| ignored_tools.iter().any(|t| t == id);
    let mut planned: Vec<(&'static str, &'static str)> = vec![
        ("protected-paths", "受保护路径与任务契约"),
        ("builtin-cycle-scan", "循环依赖扫描"),
    ];
    if !is_ignored("builtin-ui-visual-audit") && profile.has_ts_js {
        planned.push(("builtin-ui-visual-audit", "前端视觉与动效静态红线"));
    }
    if !is_ignored("gitleaks") { planned.push(("gitleaks", "Gitleaks 密钥扫描")); }
    if !is_ignored("deslop-please") && (profile.has_rust || profile.has_ts_js || profile.has_python) { planned.push(("deslop-please", "宏观架构门禁")); }
    if !is_ignored("biome") && profile.has_biome_config { planned.push(("biome", "Biome 静态检查")); }
    if !is_ignored("eslint") && profile.has_eslint_config { planned.push(("eslint", "ESLint 静态检查")); }
    if !is_ignored("ruff") && profile.has_python { planned.push(("ruff", "Ruff 静态检查")); }
    if tier.is_heavy() {
        if !is_ignored("tsc") && profile.tsconfig_rel.is_some() { planned.push(("tsc", "TypeScript 类型检查")); }
        if !is_ignored("clippy") && profile.has_rust { planned.push(("clippy", "Cargo Clippy")); }
        if profile.has_vitest && !is_ignored("project-tests-vitest") { planned.push(("project-tests-vitest", "Vitest 单元测试")); }
        else if profile.test_script_name.is_some() && !is_ignored("project-tests-npm") { planned.push(("project-tests-npm", "项目单元测试 (npm)")); }
        if !is_ignored("project-tests-rust") && profile.has_rust { planned.push(("project-tests-rust", "Cargo Test 单元测试")); }
        if !is_ignored("project-tests-python") && profile.has_python { planned.push(("project-tests-python", "Python 单元测试")); }
    }
    if tier == GateTier::Full {
        if !is_ignored("knip") && profile.has_knip_config { planned.push(("knip", "Knip 死代码扫描")); }
        if !is_ignored("cargo-machete") && profile.has_rust { planned.push(("cargo-machete", "cargo-machete 依赖检查")); }
        if !is_ignored("cargo-deny") && profile.has_rust { planned.push(("cargo-deny", "cargo-deny 供应链审计")); }
        if !is_ignored("trivy") { planned.push(("trivy", "Trivy 安全扫描")); }
        if !is_ignored("playwright") && profile.has_playwright_config { planned.push(("playwright", "Playwright 端到端回归")); }
    }
    let total = planned.len().max(1);
    let mut completed = 0usize;
    let mut checks = Vec::new();
    let push_done = |res: CheckRunResult, checks: &mut Vec<CheckRunResult>, completed: &mut usize| {
        *completed += 1;
        on_progress("check_done", &res.id, &res.name, Some(&res), *completed, total);
        checks.push(res);
    };

    // 1. Always run built-in L6 protected-paths & contract scope check first.
    on_progress("check_start", "protected-paths", "受保护路径与任务契约", None, completed, total);
    let (protected_check, protected_violations) =
        run_protected_paths_check(worktree, worktree_id, changes, policy, contract, approvals);
    push_done(protected_check, &mut checks, &mut completed);

    // 2. Always run built-in zero-dependency L2 circular dependency scanner.
    if !is_canceled() {
        on_progress("check_start", "builtin-cycle-scan", "循环依赖扫描", None, completed, total);
        push_done(run_builtin_cycle_check(worktree), &mut checks, &mut completed);
    }
    if !is_canceled() && !is_ignored("builtin-ui-visual-audit") && profile.has_ts_js {
        on_progress("check_start", "builtin-ui-visual-audit", "前端视觉与动效静态红线", None, completed, total);
        push_done(run_builtin_ui_visual_audit_with_policy(worktree, changes, visual_policy), &mut checks, &mut completed);
    }

    // 3. Tier 1 external static gates (fast, non-compiling).
    if !is_canceled() && !is_ignored("gitleaks") {
        on_progress("check_start", "gitleaks", "Gitleaks 密钥扫描", None, completed, total);
        push_done(run_gitleaks(worktree, tier, changes, doctor, is_canceled), &mut checks, &mut completed);
    }
    if !is_canceled() && !is_ignored("deslop-please") && (profile.has_rust || profile.has_ts_js || profile.has_python) {
        on_progress("check_start", "deslop-please", "宏观架构门禁", None, completed, total);
        let res = if trusted {
            run_deslop_please(worktree, is_canceled)
        } else {
            untrusted_workspace_check("deslop-please", "deslop-please（宏观架构门禁）", GovernanceLayer::L2, GateTier::Quick)
        };
        push_done(res, &mut checks, &mut completed);
    }
    if !is_canceled() && !is_ignored("biome") && profile.has_biome_config {
        on_progress("check_start", "biome", "Biome 静态检查", None, completed, total);
        let res = if trusted {
            run_biome(worktree, &profile, doctor, is_canceled)
        } else {
            untrusted_workspace_check("biome", "Biome（TS/JS 极速静态检查）", GovernanceLayer::L3, GateTier::Quick)
        };
        push_done(res, &mut checks, &mut completed);
    }
    if !is_canceled() && !is_ignored("eslint") && profile.has_eslint_config {
        on_progress("check_start", "eslint", "ESLint 静态检查", None, completed, total);
        let res = if trusted {
            run_eslint(worktree, &profile, doctor, is_canceled)
        } else {
            untrusted_workspace_check("eslint", "ESLint（JS/TS 静态检查）", GovernanceLayer::L3, GateTier::Quick)
        };
        push_done(res, &mut checks, &mut completed);
    }
    if !is_canceled() && !is_ignored("ruff") && profile.has_python {
        on_progress("check_start", "ruff", "Ruff 静态检查", None, completed, total);
        let res = if trusted {
            run_ruff(worktree, doctor, is_canceled)
        } else {
            untrusted_workspace_check("ruff", "Ruff（Python 极速静态检查）", GovernanceLayer::L3, GateTier::Quick)
        };
        push_done(res, &mut checks, &mut completed);
    }

    // 4. Tier 2 gates (typecheck, clippy, independent per-stack project tests — run in PreCommit & Full).
    if tier.is_heavy() {
        if !is_canceled() && !is_ignored("tsc") {
            if let Some(ref tsconfig) = profile.tsconfig_rel {
                on_progress("check_start", "tsc", "TypeScript 类型检查", None, completed, total);
                let res = if trusted {
                    run_tsc(worktree, &profile, tsconfig, doctor, is_canceled)
                } else {
                    untrusted_workspace_check("tsc", "TypeScript 类型检查 (tsc)", GovernanceLayer::L3, GateTier::PreCommit)
                };
                push_done(res, &mut checks, &mut completed);
            }
        }
        if !is_canceled() && !is_ignored("clippy") && profile.has_rust {
            on_progress("check_start", "clippy", "Cargo Clippy", None, completed, total);
            let res = if trusted {
                run_clippy(worktree, &profile, doctor, is_canceled)
            } else {
                untrusted_workspace_check("clippy", "Cargo Clippy（Rust 静态门禁）", GovernanceLayer::L3, GateTier::PreCommit)
            };
            push_done(res, &mut checks, &mut completed);
        }
        if !is_canceled() {
            if !trusted {
                if profile.has_vitest && !is_ignored("project-tests-vitest") {
                    on_progress("check_start", "project-tests-vitest", "Vitest 单元测试", None, completed, total);
                    push_done(untrusted_workspace_check("project-tests-vitest", "Vitest（增量单元测试）", GovernanceLayer::L4, GateTier::PreCommit), &mut checks, &mut completed);
                } else if profile.test_script_name.is_some() && !is_ignored("project-tests-npm") {
                    on_progress("check_start", "project-tests-npm", "项目单元测试 (npm)", None, completed, total);
                    push_done(untrusted_workspace_check("project-tests-npm", "项目测试套件 (npm)", GovernanceLayer::L4, GateTier::PreCommit), &mut checks, &mut completed);
                }
            } else {
                if profile.has_vitest && !is_ignored("project-tests-vitest") {
                    on_progress("check_start", "project-tests-vitest", "Vitest 单元测试", None, completed, total);
                } else if profile.test_script_name.is_some() && !is_ignored("project-tests-npm") {
                    on_progress("check_start", "project-tests-npm", "项目单元测试 (npm)", None, completed, total);
                }
                if let Some(js_check) = run_js_tests(worktree, &profile, tier, changes, doctor, is_canceled) {
                    if !is_ignored(&js_check.id) {
                        push_done(js_check, &mut checks, &mut completed);
                    }
                }
            }
        }
        if !is_canceled() && !is_ignored("project-tests-rust") && profile.has_rust {
            on_progress("check_start", "project-tests-rust", "Cargo Test 单元测试", None, completed, total);
            let res = if trusted {
                run_rust_tests(worktree, &profile, doctor, is_canceled)
            } else {
                untrusted_workspace_check("project-tests-rust", "Cargo Test（Rust 单元测试）", GovernanceLayer::L4, GateTier::PreCommit)
            };
            push_done(res, &mut checks, &mut completed);
        }
        if !is_canceled() && !is_ignored("project-tests-python") && profile.has_python {
            on_progress("check_start", "project-tests-python", "Python 单元测试", None, completed, total);
            let res = if trusted {
                run_python_tests(worktree, doctor, is_canceled)
            } else {
                untrusted_workspace_check("project-tests-python", "Pytest / Python Unittest", GovernanceLayer::L4, GateTier::PreCommit)
            };
            push_done(res, &mut checks, &mut completed);
        }
    }

    // 5. Tier 3 gates (merge-ready full dead-code, supply-chain security & optional E2E).
    if tier == GateTier::Full {
        if !is_canceled() && !is_ignored("knip") && profile.has_knip_config {
            on_progress("check_start", "knip", "Knip 死代码扫描", None, completed, total);
            let res = if trusted {
                run_knip(worktree, &profile, is_canceled)
            } else {
                untrusted_workspace_check("knip", "Knip（TS/JS 死代码与未用依赖）", GovernanceLayer::L3, GateTier::Full)
            };
            push_done(res, &mut checks, &mut completed);
        }
        if !is_canceled() && !is_ignored("cargo-machete") && profile.has_rust {
            on_progress("check_start", "cargo-machete", "cargo-machete 依赖检查", None, completed, total);
            let res = if trusted {
                run_cargo_machete(worktree, is_canceled)
            } else {
                untrusted_workspace_check("cargo-machete", "cargo-machete（Rust 冗余依赖扫描）", GovernanceLayer::L3, GateTier::Full)
            };
            push_done(res, &mut checks, &mut completed);
        }
        if !is_canceled() && !is_ignored("cargo-deny") && profile.has_rust {
            on_progress("check_start", "cargo-deny", "cargo-deny 供应链审计", None, completed, total);
            let res = if trusted {
                run_cargo_deny(worktree, is_canceled)
            } else {
                untrusted_workspace_check("cargo-deny", "cargo-deny（Rust 供应链漏洞与协议审计）", GovernanceLayer::L5, GateTier::Full)
            };
            push_done(res, &mut checks, &mut completed);
        }
        if !is_canceled() && !is_ignored("trivy") {
            on_progress("check_start", "trivy", "Trivy 安全扫描", None, completed, total);
            let res = if trusted {
                run_trivy(worktree, is_canceled)
            } else {
                untrusted_workspace_check("trivy", "Trivy（全栈依赖漏洞与配置审计）", GovernanceLayer::L5, GateTier::Full)
            };
            push_done(res, &mut checks, &mut completed);
        }
        if !is_canceled() && !is_ignored("playwright") && profile.has_playwright_config {
            on_progress("check_start", "playwright", "Playwright 端到端回归", None, completed, total);
            let res = if trusted {
                run_playwright(worktree, &profile, doctor, is_canceled)
            } else {
                untrusted_workspace_check("playwright", "Playwright（端到端界面回归）", GovernanceLayer::L4, GateTier::Full)
            };
            push_done(res, &mut checks, &mut completed);
        }
    }

    let (coverage, overall_status, verdict_label) = summarize_checks(&checks);
    let fix_prompt = build_agent_fix_prompt(
        tier,
        changes,
        policy,
        contract,
        doctor,
        &checks,
        &protected_violations,
        &coverage,
        overall_status,
    );

    ExecutionOutcome {
        checks,
        protected_violations,
        coverage,
        overall_status,
        verdict_label,
        fix_prompt,
    }
}

pub fn check_tier_for_id(check_id: &str) -> GateTier {
    match check_id {
        "protected-paths" | "builtin-cycle-scan" | "builtin-ui-visual-audit" | "gitleaks" | "deslop-please" | "biome" | "eslint" | "ruff" => GateTier::Quick,
        "tsc" | "clippy" | "project-tests-vitest" | "project-tests-npm" | "project-tests-rust" | "project-tests-python" => GateTier::PreCommit,
        _ => GateTier::Full,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn execute_single_check(
    worktree: &Path,
    worktree_id: &str,
    check_id: &str,
    tier: GateTier,
    changes: &GitChangeSnapshot,
    policy: &ProtectedPathsPolicy,
    visual_policy: &VisualGatePolicy,
    contract: Option<&TaskContract>,
    approvals: &[FileApproval],
    doctor: &ToolchainDoctorReport,
    trusted: bool,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> Result<(CheckRunResult, Option<Vec<ProtectedViolation>>), String> {
    if !trusted && !matches!(check_id, "protected-paths" | "builtin-cycle-scan" | "builtin-ui-visual-audit" | "gitleaks") {
        return Ok((
            untrusted_workspace_check(check_id, check_id, GovernanceLayer::L6, check_tier_for_id(check_id)),
            None,
        ));
    }
    let profile = detect_repo_profile(worktree);
    match check_id {
        "protected-paths" => {
            let (check, violations) =
                run_protected_paths_check(worktree, worktree_id, changes, policy, contract, approvals);
            Ok((check, Some(violations)))
        }
        "builtin-cycle-scan" => Ok((run_builtin_cycle_check(worktree), None)),
        "builtin-ui-visual-audit" => Ok((run_builtin_ui_visual_audit_with_policy(worktree, changes, visual_policy), None)),
        "gitleaks" => Ok((run_gitleaks(worktree, tier, changes, doctor, is_canceled), None)),
        "deslop-please" => Ok((run_deslop_please(worktree, is_canceled), None)),
        "biome" => Ok((run_biome(worktree, &profile, doctor, is_canceled), None)),
        "eslint" => Ok((run_eslint(worktree, &profile, doctor, is_canceled), None)),
        "ruff" => Ok((run_ruff(worktree, doctor, is_canceled), None)),
        "tsc" => {
            let tsconfig = profile
                .tsconfig_rel
                .as_deref()
                .ok_or_else(|| "GOVERNANCE_CHECK_NOT_APPLICABLE".to_owned())?;
            Ok((run_tsc(worktree, &profile, tsconfig, doctor, is_canceled), None))
        }
        "clippy" => Ok((run_clippy(worktree, &profile, doctor, is_canceled), None)),
        "project-tests-vitest" | "project-tests-npm" => {
            let check = run_js_tests(worktree, &profile, tier, changes, doctor, is_canceled)
                .ok_or_else(|| "GOVERNANCE_CHECK_NOT_APPLICABLE".to_owned())?;
            Ok((check, None))
        }
        "project-tests-rust" => Ok((run_rust_tests(worktree, &profile, doctor, is_canceled), None)),
        "project-tests-python" => Ok((run_python_tests(worktree, doctor, is_canceled), None)),
        "knip" => Ok((run_knip(worktree, &profile, is_canceled), None)),
        "cargo-machete" => Ok((run_cargo_machete(worktree, is_canceled), None)),
        "cargo-deny" => Ok((run_cargo_deny(worktree, is_canceled), None)),
        "trivy" => Ok((run_trivy(worktree, is_canceled), None)),
        "playwright" => Ok((run_playwright(worktree, &profile, doctor, is_canceled), None)),
        _ => Err("GOVERNANCE_CHECK_UNKNOWN".to_owned()),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn rebuild_outcome_summary(
    tier: GateTier,
    changes: &GitChangeSnapshot,
    policy: &ProtectedPathsPolicy,
    contract: Option<&TaskContract>,
    doctor: &ToolchainDoctorReport,
    checks: &[CheckRunResult],
    violations: &[ProtectedViolation],
) -> (CoverageSummary, OverallStatus, String, String) {
    let (coverage, overall_status, verdict_label) = summarize_checks(checks);
    let fix_prompt = build_agent_fix_prompt(
        tier,
        changes,
        policy,
        contract,
        doctor,
        checks,
        violations,
        &coverage,
        overall_status,
    );
    (coverage, overall_status, verdict_label, fix_prompt)
}

pub fn summarize_checks(checks: &[CheckRunResult]) -> (CoverageSummary, OverallStatus, String) {
    let applicable = checks.len();
    let mut executed = 0usize;
    let mut missing = 0usize;
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut env_blocked = 0usize;
    let mut blocked = 0usize;

    for c in checks {
        match c.status {
            GateStatus::Pass | GateStatus::Cached => {
                executed += 1;
                passed += 1;
            }
            GateStatus::Fail => {
                executed += 1;
                if c.failure_kind == Some(FailureKind::EnvironmentBlocked) {
                    env_blocked += 1;
                } else {
                    failed += 1;
                }
            }
            GateStatus::Blocked => {
                executed += 1;
                blocked += 1;
            }
            GateStatus::NotRun => {
                missing += 1;
            }
        }
    }
    let coverage_pct = if applicable == 0 {
        0
    } else {
        ((executed * 100) / applicable) as u8
    };
    let coverage = CoverageSummary {
        executed,
        applicable,
        missing,
        passed,
        failed,
        env_blocked,
        blocked,
        coverage_pct,
    };

    let (overall, label) = if blocked > 0 {
        (OverallStatus::Blocked, format!("受阻（{blocked} 项阻断 · 覆盖 {executed}/{applicable}）"))
    } else if failed > 0 {
        (OverallStatus::Fail, format!("未通过（{failed} 项失败 · 覆盖 {executed}/{applicable}）"))
    } else if env_blocked > 0 {
        (
            OverallStatus::Partial,
            format!("本机环境受限（{passed}/{applicable} 通过 · {env_blocked} 项因环境限制未完整运行）"),
        )
    } else if executed == 0 {
        (OverallStatus::NotRun, "未运行（缺少可用门禁工具）".to_owned())
    } else if missing > 0 {
        (
            OverallStatus::Partial,
            format!("部分检查通过（{passed}/{applicable} · {missing} 项缺工具未检）"),
        )
    } else {
        (OverallStatus::Pass, format!("全部通过（{passed}/{applicable}）"))
    };

    (coverage, overall, label)
}

fn tier_label_zh(tier: GateTier) -> &'static str {
    match tier {
        GateTier::Quick => "快速自检",
        GateTier::PreCommit => "提交前检查",
        GateTier::Full => "合并前全量",
    }
}

fn overall_label_zh(overall: OverallStatus) -> &'static str {
    match overall {
        OverallStatus::Pass => "全部通过",
        OverallStatus::Partial => "部分覆盖",
        OverallStatus::Fail => "未通过",
        OverallStatus::Blocked => "受阻",
        OverallStatus::NotRun => "未体检",
    }
}

fn violation_reason_zh(reason: ViolationReason) -> &'static str {
    match reason {
        ViolationReason::ProtectedPath => "受保护治理路径",
        ViolationReason::ForbiddenPath => "任务合同禁止路径",
        ViolationReason::OutsideAllowedPaths => "超出任务允许范围",
    }
}

fn redact_secret_patterns(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let step1 = PRIVATE_KEY_BLOCK_RE.replace_all(raw, "[REDACTED_PRIVATE_KEY]");
    let step2 = TOKEN_SECRET_RE.replace_all(&step1, "[REDACTED]");
    let step3 = BEARER_SECRET_RE.replace_all(&step2, "${1}[REDACTED]");
    ASSIGN_SECRET_RE
        .replace_all(&step3, "${1}[REDACTED]${2}")
        .into_owned()
}

#[allow(clippy::too_many_arguments)]
fn build_agent_fix_prompt(
    tier: GateTier,
    changes: &GitChangeSnapshot,
    policy: &ProtectedPathsPolicy,
    contract: Option<&TaskContract>,
    doctor: &ToolchainDoctorReport,
    checks: &[CheckRunResult],
    violations: &[ProtectedViolation],
    coverage: &CoverageSummary,
    overall: OverallStatus,
) -> String {
    let mut lines = Vec::new();
    let tier_label = tier_label_zh(tier);
    let overall_label = overall_label_zh(overall);
    let sha_short = changes
        .head_sha
        .as_deref()
        .map(|s| &s[..s.len().min(8)])
        .unwrap_or("unborn");
    let branch_label = changes.branch.as_deref().unwrap_or("detached/unknown");

    lines.push(format!("[Helm 检测报告 | 质量门禁·{tier_label}]"));
    if !doctor.worktree_path.is_empty() {
        lines.push(format!("工作区路径：`{}`", doctor.worktree_path));
    }
    lines.push(format!(
        "分支 / HEAD：`{branch_label}` @ `{sha_short}` | 状态：{overall_label}"
    ));
    lines.push(format!(
        "执行覆盖：{}/{} 项（通过 {} · 失败 {} · 受阻 {} · 缺失工具未检 {}）",
        coverage.executed,
        coverage.applicable,
        coverage.passed,
        coverage.failed,
        coverage.blocked,
        coverage.missing
    ));
    lines.push(
        "说明：以下内容由 Helm 本地确定性检测工具生成，仅陈述观测到的事实、原始定位与生效边界，不包含预设解决方案。"
            .to_owned(),
    );

    if !violations.is_empty() {
        lines.push(String::new());
        lines.push("【边界与受保护路径命中事实】".to_owned());
        for v in violations.iter().take(15) {
            lines.push(format!(
                "- `{}`（命中类别：{}；变更来源：{}）",
                v.path,
                violation_reason_zh(v.reason),
                v.source
            ));
        }
    }

    let mut diag_count = 0usize;
    let mut seen = BTreeSet::new();
    let cap = policy.max_diagnostics_in_prompt.clamp(5, 60);
    let mut issue_lines = Vec::new();
    for check in checks {
        if check.status != GateStatus::Fail && check.status != GateStatus::Blocked {
            continue;
        }
        let status_label = if check.status == GateStatus::Blocked {
            "受阻"
        } else {
            "失败"
        };
        let exit_part = check
            .exit_code
            .map(|code| format!("，退出码 {code}"))
            .unwrap_or_default();
        issue_lines.push(format!(
            "- [{:?}] {}（状态：{}{}）",
            check.layer, check.name, status_label, exit_part
        ));
        if let Some(ref cmd) = check.command_preview {
            issue_lines.push(format!("  执行命令：`{}`", redact_secret_patterns(cmd)));
        }
        if check.diagnostics.is_empty() {
            issue_lines.push(format!(
                "  观测摘要：{}",
                redact_secret_patterns(&check.summary)
            ));
            diag_count += 1;
        } else {
            for d in &check.diagnostics {
                if diag_count >= cap {
                    break;
                }
                let loc = match (&d.file, d.line, d.column) {
                    (Some(f), Some(l), Some(c)) => format!("{f}:{l}:{c}"),
                    (Some(f), Some(l), None) => format!("{f}:{l}"),
                    (Some(f), None, _) => f.clone(),
                    _ => check.id.clone(),
                };
                let rule = d.rule_id.as_deref().unwrap_or("");
                let msg = redact_secret_patterns(&d.message);
                let key = format!("{loc}|{rule}|{msg}");
                if !seen.insert(key) {
                    continue;
                }
                let rule_part = if rule.is_empty() {
                    String::new()
                } else {
                    format!(" ({rule})")
                };
                issue_lines.push(format!("  - `{loc}`{rule_part}: {msg}"));
                diag_count += 1;
            }
        }
    }

    if !issue_lines.is_empty() {
        lines.push(String::new());
        lines.push("【观测到的失败与受阻项】".to_owned());
        lines.extend(issue_lines);
    }

    let missing_checks: Vec<&CheckRunResult> = checks
        .iter()
        .filter(|c| c.status == GateStatus::NotRun)
        .collect();
    if !missing_checks.is_empty() {
        lines.push(String::new());
        lines.push("【未覆盖的检测缺口（本机缺失工具）】".to_owned());
        for check in missing_checks {
            let tool = doctor.tools.iter().find(|t| t.id == check.id);
            let reason = tool
                .map(|t| t.reason.as_str())
                .filter(|r| !r.is_empty())
                .unwrap_or("适用当前仓库技术栈");
            let hint_part = tool
                .map(|t| t.install_hint.as_str())
                .filter(|h| !h.is_empty())
                .map(|h| format!("；环境参考线索：`{h}`"))
                .unwrap_or_default();
            lines.push(format!(
                "- [{:?}] {}（探测状态：本机未发现可用可执行文件，未计入通过；适用依据：{}{hint_part}）",
                check.layer, check.name, reason
            ));
        }
    }

    lines.push(String::new());
    lines.push("【当前生效边界与规范引用】".to_owned());
    if let Some(c) = contract {
        lines.push(format!(
            "- 任务范围：`{}` — {}（摘要 `{}`）",
            c.task_id,
            c.title,
            &c.contract_digest[..c.contract_digest.len().min(12)]
        ));
        if !c.goal.trim().is_empty() {
            lines.push(format!("- 任务目标：{}", redact_secret_patterns(c.goal.trim())));
        }
        if !c.allowed_paths.is_empty() {
            lines.push(format!("- 允许修改路径：{}", c.allowed_paths.join(", ")));
        }
        if !c.forbidden_paths.is_empty() {
            lines.push(format!("- 禁止修改路径：{}", c.forbidden_paths.join(", ")));
        }
        let pending_ac: Vec<&str> = c
            .acceptance
            .iter()
            .filter(|a| !a.checked)
            .map(|a| a.text.as_str())
            .collect();
        if !pending_ac.is_empty() {
            lines.push(format!("- 未完成验收项：{}", pending_ac.join("；")));
        }
    }
    if !policy.protected_paths.is_empty() {
        let mode = if policy.allow_protected_edits {
            "当前为临时放行状态"
        } else {
            "严格拦截中"
        };
        let preview: Vec<&str> = policy
            .protected_paths
            .iter()
            .take(10)
            .map(|s| s.as_str())
            .collect();
        let extra = if policy.protected_paths.len() > 10 {
            format!(" 等共 {} 条", policy.protected_paths.len())
        } else {
            String::new()
        };
        lines.push(format!(
            "- 受保护路径（{}）：{}{}",
            mode,
            preview.join(", "),
            extra
        ));
    }
    if let Some(ref review) = doctor.docs.review_md_path {
        lines.push(format!("- 评审规范引用：`{review}`"));
    }
    if let Some(ref agents) = doctor.docs.agents_md_path {
        lines.push(format!("- 仓库规范引用：`{agents}`"));
    }

    lines.push(String::new());
    lines.push("【复测验收条件】".to_owned());
    lines.push(format!(
        "- 重新执行「{tier_label}」后，上述失败与受阻检查项退出码均为 0。"
    ));
    lines.push("- 工作区变更不触碰受保护路径且保持在任务允许范围内。".to_owned());
    lines.push("- 检查规则、白名单与测试断言未被放宽、注释或删减。".to_owned());

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_headline_skips_closing_braces_and_surfaces_ps_policy() {
        let out = "ℹ fail 14\n✖ Windows statusline helper\n  AssertionError: UnauthorizedAccess about_Execution_Policies\n  }\n";
        let headline = extract_failure_headline(out, "");
        assert!(headline.contains("14 项测试未通过"));
        assert!(headline.contains("PowerShell"));
        assert!(!headline.ends_with('}'));

        let generic = "✔ passed test\n✖ should handle timeout\n  code: 'ERR'\n}\n";
        let headline2 = extract_failure_headline(generic, "");
        assert!(headline2.contains("should handle timeout"));
        assert_ne!(headline2, "}");

        // Auth test mentioning UnauthorizedAccess must NOT be hijacked as a PowerShell policy error.
        let auth_out = "✖ API rejects UnauthorizedAccess token\n";
        let auth_headline = extract_failure_headline(auth_out, "");
        assert!(!auth_headline.contains("PowerShell"));
        assert!(auth_headline.contains("UnauthorizedAccess"));

        // Cargo test stdout failure must take priority over generic stderr `error: test failed`.
        let cargo_stdout = "running 3 tests\ntest pricing::floor_matches ... FAILED\n";
        let cargo_stderr = "error: test failed, to rerun pass `-p usage-engine`\n";
        let cargo_headline = extract_failure_headline(cargo_stdout, cargo_stderr);
        assert!(cargo_headline.contains("test pricing::floor_matches ... FAILED"));

        // Secrets in failure headline must be redacted before surfacing in summary.
        let secret_out = "Error: failed with Bearer sk-proj-secret1234567890abcdef\n";
        let redacted = redact_secret_patterns(&extract_failure_headline(secret_out, ""));
        assert!(!redacted.contains("sk-proj-secret1234567890abcdef"));
    }

    #[test]
    fn doctor_detects_ui_playwright_cwd_and_ignores_bare_playwright_dep() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"devDependencies":{"playwright":"^1.50.0"}}"#,
        )
        .unwrap();
        let profile_bare = crate::doctor::detect_repo_profile(tmp.path());
        assert!(!profile_bare.has_playwright_config);
        assert_eq!(profile_bare.playwright_cwd, None);

        std::fs::create_dir_all(tmp.path().join("ui")).unwrap();
        std::fs::write(tmp.path().join("ui/playwright.config.ts"), "export default {};").unwrap();
        let profile_ui = crate::doctor::detect_repo_profile(tmp.path());
        assert!(profile_ui.has_playwright_config);
        assert_eq!(profile_ui.playwright_cwd.as_deref(), Some("ui"));

        // When root package.json defines test:e2e alongside ui/playwright.config.ts,
        // playwright_cwd must reset to None so npm runs the root script from worktree root.
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"scripts":{"test:e2e":"playwright test"}}"#,
        )
        .unwrap();
        let profile_root_script = crate::doctor::detect_repo_profile(tmp.path());
        assert!(profile_root_script.has_playwright_config);
        assert_eq!(profile_root_script.playwright_script_name.as_deref(), Some("test:e2e"));
        assert_eq!(profile_root_script.playwright_cwd, None);
    }

    #[test]
    fn parses_v2_knip_machete_deny_and_trivy_diagnostics() {
        let cwd = Path::new("E:/repo");
        let knip_json = r#"{"files":["src/orphan.ts"],"issues":[{"file":"src/a.ts","exports":[{"name":"deadFn","line":8,"col":1}]}]}"#;
        let knip_diags = parse_knip_json(knip_json, "", "knip", GovernanceLayer::L3, cwd);
        assert_eq!(knip_diags.len(), 2);
        assert_eq!(knip_diags[0].rule_id.as_deref(), Some("unused-file"));
        assert_eq!(knip_diags[1].line, Some(8));

        let machete_out = "helm-governance -- crates/helm-governance/Cargo.toml:\n        unused_crate\n";
        let machete_diags = parse_cargo_machete(machete_out, "", "cargo-machete", GovernanceLayer::L3, cwd);
        assert_eq!(machete_diags.len(), 1);
        assert!(machete_diags[0].message.contains("unused_crate"));

        let deny_out = "{\"type\":\"diagnostic\",\"fields\":{\"severity\":\"error\",\"code\":\"A001\",\"message\":\"RUSTSEC advisory found\"}}\n";
        let deny_diags = parse_cargo_deny_json(deny_out, "", "cargo-deny", GovernanceLayer::L5, cwd);
        assert_eq!(deny_diags.len(), 1);
        assert_eq!(deny_diags[0].rule_id.as_deref(), Some("A001"));

        let trivy_out = r#"{"Results":[{"Target":"package-lock.json","Vulnerabilities":[{"VulnerabilityID":"CVE-2026-0001","PkgName":"demo","InstalledVersion":"1.0.0","FixedVersion":"1.0.1","Severity":"HIGH","Title":"Sample vuln"}]}]}"#;
        let trivy_diags = parse_trivy_json(trivy_out, "", "trivy", GovernanceLayer::L5, cwd);
        assert_eq!(trivy_diags.len(), 1);
        assert_eq!(trivy_diags[0].rule_id.as_deref(), Some("CVE-2026-0001"));
        assert!(trivy_diags[0].message.contains("1.0.1"));

        let biome_out = r#"{"diagnostics":[{"category":"lint/style/useConst","severity":"error","description":"Use const instead of let","location":{"path":{"file":"src/app.ts"},"start":{"line":4,"column":2}}}]}"#;
        let biome_diags = parse_biome_json(biome_out, "", "biome", GovernanceLayer::L3, cwd);
        assert_eq!(biome_diags.len(), 1);
        assert_eq!(biome_diags[0].rule_id.as_deref(), Some("lint/style/useConst"));
        assert_eq!(biome_diags[0].file.as_deref(), Some("src/app.ts"));
        assert_eq!(biome_diags[0].line, Some(4));
    }

    #[test]
    fn missing_clippy_in_doctor_emits_honest_not_run_never_fail() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        let profile = detect_repo_profile(tmp.path());
        let doctor = ToolchainDoctorReport {
            project_id: "p1".to_owned(),
            worktree_path: tmp.path().to_string_lossy().into_owned(),
            stacks: vec!["rust".to_owned()],
            docs: crate::models::DocPresence::default(),
            tools: vec![crate::models::ToolDoctorEntry {
                id: "clippy".to_owned(),
                name: "Cargo Clippy".to_owned(),
                layer: GovernanceLayer::L3,
                tier: GateTier::PreCommit,
                applicable: true,
                installed: false,
                version: None,
                resolved_path: None,
                install_hint: "rustup component add clippy".to_owned(),
                reason: "test".to_owned(),
            }],
            applicable_count: 1,
            installed_count: 0,
            scanned_at: "2026-12-06T00:00:00Z".to_owned(),
        };
        let res = run_clippy(tmp.path(), &profile, &doctor, &|| false);
        assert_eq!(res.status, GateStatus::NotRun);
        assert!(!profile.has_knip_config);
    }

    #[test]
    fn vitest_detects_ui_cwd_and_omits_changed_flag_on_unborn_repo() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("ui")).unwrap();
        fs::write(
            tmp.path().join("ui/package.json"),
            r#"{"devDependencies":{"vitest":"^3.0.0"}}"#,
        )
        .unwrap();
        let profile = detect_repo_profile(tmp.path());
        assert!(profile.has_vitest);
        assert_eq!(profile.vitest_cwd.as_deref(), Some("ui"));

        let unborn = GitChangeSnapshot {
            is_git: true,
            head_sha: None,
            ..Default::default()
        };
        assert_eq!(build_vitest_args(GateTier::PreCommit, &unborn), vec!["run"]);

        let committed = GitChangeSnapshot {
            is_git: true,
            head_sha: Some("abcdef12".to_owned()),
            ..Default::default()
        };
        assert_eq!(
            build_vitest_args(GateTier::PreCommit, &committed),
            vec!["run", "--changed"]
        );
        assert_eq!(build_vitest_args(GateTier::Full, &committed), vec!["run"]);
    }

    #[test]
    fn factual_prompt_reports_observations_missing_tools_and_redacts_secrets_without_solutions() {
        let changes = GitChangeSnapshot {
            is_git: true,
            branch: Some("main".to_owned()),
            head_sha: Some("1234567890abcdef".to_owned()),
            ..Default::default()
        };
        let policy = ProtectedPathsPolicy {
            version: 1,
            protected_paths: vec!["AGENTS.md".to_owned(), "REVIEW.md".to_owned()],
            allow_protected_edits: false,
            max_diagnostics_in_prompt: 25,
        };
        let doctor = ToolchainDoctorReport {
            project_id: "p1".to_owned(),
            worktree_path: "E:/repo/helm".to_owned(),
            stacks: vec!["typescript".to_owned()],
            docs: crate::models::DocPresence {
                has_review_md: true,
                review_md_path: Some("REVIEW.md".to_owned()),
                has_agents_md: true,
                agents_md_path: Some("AGENTS.md".to_owned()),
                ..Default::default()
            },
            tools: vec![crate::models::ToolDoctorEntry {
                id: "gitleaks".to_owned(),
                name: "Gitleaks".to_owned(),
                layer: GovernanceLayer::L5,
                tier: GateTier::Quick,
                applicable: true,
                installed: false,
                version: None,
                resolved_path: None,
                install_hint: "winget install Gitleaks.Gitleaks".to_owned(),
                reason: "所有仓库默认适用".to_owned(),
            }],
            applicable_count: 2,
            installed_count: 1,
            scanned_at: "2026-12-08T00:00:00Z".to_owned(),
        };
        let checks = vec![
            CheckRunResult {
                id: "eslint".to_owned(),
                name: "ESLint".to_owned(),
                layer: GovernanceLayer::L3,
                tier: GateTier::Quick,
                status: GateStatus::Fail,
                failure_kind: Some(FailureKind::CodeDefect),
                exit_code: Some(1),
                duration_ms: 420,
                summary: "1 error".to_owned(),
                diagnostics: vec![GovernanceDiagnostic {
                    tool_id: "eslint".to_owned(),
                    layer: GovernanceLayer::L3,
                    severity: DiagnosticSeverity::Error,
                    rule_id: Some("no-unused-vars".to_owned()),
                    file: Some("ui/src/app.ts".to_owned()),
                    line: Some(18),
                    column: Some(5),
                    message: "leaked ghp_1234567890abcdefghij token in test".to_owned(),
                }],
                command_preview: Some("npm run lint".to_owned()),
                raw_output: None,
                truncated: false,
            },
            CheckRunResult {
                id: "gitleaks".to_owned(),
                name: "Gitleaks".to_owned(),
                layer: GovernanceLayer::L5,
                tier: GateTier::Quick,
                status: GateStatus::NotRun,
                failure_kind: None,
                exit_code: None,
                duration_ms: 0,
                summary: "not installed".to_owned(),
                diagnostics: Vec::new(),
                command_preview: None,
                raw_output: None,
                truncated: false,
            },
        ];
        let violations = vec![ProtectedViolation {
            path: "AGENTS.md".to_owned(),
            reason: ViolationReason::ProtectedPath,
            source: "unstaged".to_owned(),
            matched_rule: Some("AGENTS.md".to_owned()),
            content_sha256: None,
            modified_at: None,
            added: None,
            removed: None,
        }];
        let (coverage, overall, _) = summarize_checks(&checks);
        let prompt = build_agent_fix_prompt(
            GateTier::Quick,
            &changes,
            &policy,
            None,
            &doctor,
            &checks,
            &violations,
            &coverage,
            overall,
        );
        assert!(prompt.contains("[Helm 检测报告 | 质量门禁·快速自检]"));
        assert!(prompt.contains("npm run lint"));
        assert!(prompt.contains("退出码 1"));
        assert!(prompt.contains("ui/src/app.ts:18:5"));
        assert!(prompt.contains("【未覆盖的检测缺口（本机缺失工具）】"));
        assert!(prompt.contains("Gitleaks"));
        assert!(prompt.contains("AGENTS.md"));
        assert!(prompt.contains("不包含预设解决方案"));
        assert!(prompt.contains("[REDACTED]"));
        assert!(!prompt.contains("ghp_1234567890abcdefghij"));
        assert!(!prompt.contains("请恢复这些文件"));
        assert!(!prompt.contains("需从根因修复"));

        // Verify private-key redaction does not drop text before/after key block and catches Bearer/key=value/xoxa
        let multi = "before ghp_1234567890abcdefghij -----BEGIN RSA PRIVATE KEY-----\nMIIEow\n-----END RSA PRIVATE KEY----- after Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9 api_key=\"secret_value_123456\" xoxa-1234567890abcdef tail-ok";
        let clean_multi = redact_secret_patterns(multi);
        assert!(clean_multi.contains("before [REDACTED] [REDACTED_PRIVATE_KEY] after Bearer [REDACTED]"));
        assert!(clean_multi.contains("api_key=\"[REDACTED]\""));
        assert!(clean_multi.contains("tail-ok"));
        assert!(!clean_multi.contains("ghp_123456"));
        assert!(!clean_multi.contains("MIIEow"));
        assert!(!clean_multi.contains("eyJhbGci"));
        assert!(!clean_multi.contains("secret_value_123456"));
        assert!(!clean_multi.contains("xoxa-123456"));
    }

    #[test]
    fn host_env_policy_block_recognizes_multiline_node_test_and_keeps_real_code_defects() {
        let multiline_ps = r#"
✖ powershell script test (42ms)
  AssertionError [ERR_ASSERTION]: Expected values to be strictly equal:
  1 !== 0
    at TestContext.<anonymous> (test.js:12:10)
  stderr: 无法加载文件 C:\foo\bar.ps1，因为在此系统上禁止运行脚本。有关详细信息，请参阅 https:/go.microsoft.com/fwlink/?LinkID=135170 中的 about_Execution_Policies。
ℹ tests 10
ℹ fail 1
"#;
        assert!(
            is_host_environment_policy_block(multiline_ps, ""),
            "multi-line node:test AssertionError caused by PowerShell policy must classify as EnvironmentBlocked"
        );

        let mixed = r#"
✖ powershell script test (42ms)
  AssertionError [ERR_ASSERTION]: exit 1
  stderr: PSSecurityException about_Execution_Policies
✖ real math bug (5ms)
  AssertionError [ERR_ASSERTION]: 2 !== 3
    at TestContext.<anonymous> (math.test.js:4:8)
"#;
        assert!(
            !is_host_environment_policy_block(mixed, ""),
            "mixed run containing an unrelated AssertionError must remain CodeDefect"
        );

        let env_check = CheckRunResult {
            id: "project-tests-npm".to_owned(),
            name: "项目测试套件".to_owned(),
            layer: GovernanceLayer::L6,
            tier: GateTier::PreCommit,
            status: GateStatus::Fail,
            failure_kind: Some(FailureKind::EnvironmentBlocked),
            exit_code: Some(1),
            duration_ms: 500,
            summary: "本机 PowerShell 执行策略禁止运行未签名脚本".to_owned(),
            diagnostics: Vec::new(),
            command_preview: Some("npm test".to_owned()),
            raw_output: None,
            truncated: false,
        };
        let (cov, overall, _) = summarize_checks(&[env_check]);
        assert_eq!(cov.failed, 0, "env_blocked must NOT pollute failed count");
        assert_eq!(cov.env_blocked, 1);
        assert_eq!(overall, OverallStatus::Partial);
    }
}
