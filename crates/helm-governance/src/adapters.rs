//! Deterministic gate adapters (L2–L6), structured diagnostic parsers,
//! honest coverage aggregation, and compact fix-prompt synthesis for external Agents.

use crate::cycle_scan::scan_circular_dependencies;
use crate::doctor::{detect_repo_profile, DetectedRepoProfile};
use crate::models::{
    CheckRunResult, CoverageSummary, DiagnosticSeverity, GateStatus, GateTier,
    GovernanceDiagnostic, GovernanceLayer, OverallStatus, ProtectedPathsPolicy, ProtectedViolation,
    TaskContract, ToolchainDoctorReport, ViolationReason,
};
use crate::policy::{evaluate_violations, GitChangeSnapshot};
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

fn doctor_says_missing(doctor: &ToolchainDoctorReport, tool_id: &str) -> bool {
    doctor
        .tools
        .iter()
        .any(|t| t.id == tool_id && t.applicable && !t.installed)
}

fn attach_safe_cargo_target_dir(spec: &mut RunSpec, worktree: &Path) {
    if !cfg!(windows) || std::env::var_os("CARGO_TARGET_DIR").is_some() {
        return;
    }
    let path_str = worktree.to_string_lossy();
    if path_str.is_ascii() {
        return;
    }
    // MinGW `ld.exe` on Windows fails on non-ASCII `CARGO_TARGET_DIR` paths.
    let mut h = Sha256::new();
    h.update(path_str.as_bytes());
    let tag = &format!("{:x}", h.finalize())[..10];
    let safe_dir = std::env::temp_dir().join(format!("helm-gov-cargo-{tag}"));
    spec.env.insert(
        "CARGO_TARGET_DIR".to_owned(),
        safe_dir.to_string_lossy().into_owned(),
    );
}

static TSC_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([^\s(][^(]*)\((\d+),(\d+)\):\s*(error|warning)\s+(TS\d+):\s*(.+)$")
        .expect("valid TSC_LINE_RE")
});
static GENERIC_FILE_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([A-Za-z0-9_./\\-]+\.[A-Za-z0-9]+):(\d+)(?::(\d+))?\s*[:\-]\s*(.+)$")
        .expect("valid GENERIC_FILE_LINE_RE")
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
        exit_code: None,
        duration_ms: 0,
        summary: format!("本机未安装，未执行（不计为通过；安装提示：{install_hint}）"),
        diagnostics: Vec::new(),
        command_preview: None,
        truncated: false,
    }
}

fn run_protected_paths_check(
    changes: &GitChangeSnapshot,
    policy: &ProtectedPathsPolicy,
    contract: Option<&TaskContract>,
) -> (CheckRunResult, Vec<ProtectedViolation>) {
    let started = Instant::now();
    let violations = evaluate_violations(&changes.changed_files, policy, contract);
    let diagnostics: Vec<GovernanceDiagnostic> = violations
        .iter()
        .take(MAX_DIAGNOSTICS_PER_CHECK)
        .map(|v| {
            let (rule, msg) = match v.reason {
                ViolationReason::ProtectedPath => (
                    "protected-path-modified",
                    format!("改动了受保护治理文件 ({})，必须由人工明确批准后才能放行", v.source),
                ),
                ViolationReason::ForbiddenPath => (
                    "contract-forbidden-path",
                    format!("改动命中任务合同禁止路径 ({})", v.source),
                ),
                ViolationReason::OutsideAllowedPaths => (
                    "contract-out-of-scope",
                    format!("改动超出任务合同允许路径范围 ({})", v.source),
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

    let (status, summary) = if violations.is_empty() {
        (
            GateStatus::Pass,
            if changes.is_git {
                format!(
                    "已校验 {} 个变更文件，未触碰受保护路径或合同越界范围",
                    changes.changed_files.len()
                )
            } else {
                "非 Git 目录，跳过 Diff 越界检查".to_owned()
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
        exit_code: Some(if violations.is_empty() { 0 } else { 2 }),
        duration_ms: started.elapsed().as_millis() as u64,
        summary,
        diagnostics,
        command_preview: Some("helm-governance protected-paths diff".to_owned()),
        truncated: violations.len() > MAX_DIAGNOSTICS_PER_CHECK,
    };
    (check, violations)
}

fn run_builtin_cycle_check(worktree: &Path) -> CheckRunResult {
    let started = Instant::now();
    let mut diags = scan_circular_dependencies(worktree);
    let total = diags.len();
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
        exit_code: Some(if total == 0 { 0 } else { 1 }),
        duration_ms: started.elapsed().as_millis() as u64,
        summary: if total == 0 {
            "未发现 TS/JS 或 Rust Crate 内模块循环依赖".to_owned()
        } else {
            format!("发现 {total} 处模块循环依赖，请按单向分层解耦")
        },
        diagnostics: diags,
        command_preview: Some("helm-governance builtin-cycle-scan".to_owned()),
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
                exit_code: Some(0),
                duration_ms: 0,
                summary: "当前工作区无待检变更文件（全仓扫描请运行合并前全量 Tier 3）".to_owned(),
                diagnostics: Vec::new(),
                command_preview: Some("gitleaks dir <changed-files> --redact".to_owned()),
                truncated: false,
            };
        }
        if scan_targets.len() <= 30 {
            let started = Instant::now();
            let mut diags = Vec::new();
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
                        exit_code: None,
                        duration_ms: started.elapsed().as_millis() as u64,
                        summary: "已被新的体检请求取消".to_owned(),
                        diagnostics: Vec::new(),
                        command_preview: Some("gitleaks dir <changed-files> --redact".to_owned()),
                        truncated: false,
                    };
                }
                let mut spec = RunSpec::new(
                    exe.clone(),
                    vec![
                        "dir".to_owned(),
                        rel.clone(),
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
                            exit_code: None,
                            duration_ms: started.elapsed().as_millis() as u64,
                            summary: format!("Gitleaks 启动失败：{code}"),
                            diagnostics: Vec::new(),
                            command_preview: Some(format!("gitleaks dir {rel} --redact")),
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
                                exit_code: out.exit_code,
                                duration_ms: started.elapsed().as_millis() as u64,
                                summary: if out.canceled {
                                    "已被新的体检请求取消".to_owned()
                                } else {
                                    format!("Gitleaks 扫描 `{rel}` 超时")
                                },
                                diagnostics: diags,
                                command_preview: Some(format!("gitleaks dir {rel} --redact")),
                                truncated: out.truncated || truncated,
                            };
                        }
                        truncated |= out.truncated;
                        parse_gitleaks_json(&out.stdout, &mut diags);
                        if !out.success() {
                            any_failed = true;
                            last_exit = out.exit_code;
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
                exit_code: last_exit,
                duration_ms: started.elapsed().as_millis() as u64,
                summary: if ok {
                    format!("已扫描 {} 个变更文件，未发现硬编码密钥或敏感凭据泄露", scan_targets.len())
                } else {
                    format!("在变更文件中检测到 {} 处疑似密钥泄露（值已脱敏），请立即清理", diags.len().max(1))
                },
                diagnostics: diags,
                command_preview: Some(format!("gitleaks dir <{} changed files> --redact", scan_targets.len())),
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
            exit_code: None,
            duration_ms: 0,
            summary: format!("Gitleaks 启动失败：{code}"),
            diagnostics: Vec::new(),
            command_preview: Some(preview),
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
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: if out.canceled {
                        "已被新的体检请求取消".to_owned()
                    } else {
                        format!("Gitleaks 扫描超时（>{}s）", spec.timeout.as_secs())
                    },
                    diagnostics: Vec::new(),
                    command_preview: Some(preview),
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
                exit_code: out.exit_code,
                duration_ms: out.duration_ms,
                summary: if ok {
                    "未发现硬编码密钥或敏感凭据泄露".to_owned()
                } else {
                    format!("检测到 {} 处疑似密钥泄露（值已脱敏），请立即清理", diags.len().max(1))
                },
                diagnostics: diags,
                command_preview: Some(preview),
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
            exit_code: None,
            duration_ms: 0,
            summary: format!("deslop-please 启动失败：{code}"),
            diagnostics: Vec::new(),
            command_preview: Some(preview),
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
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: if out.canceled {
                        "已取消".to_owned()
                    } else {
                        "deslop-please 执行超时（>25s）".to_owned()
                    },
                    diagnostics: Vec::new(),
                    command_preview: Some(preview),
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
                exit_code: out.exit_code,
                duration_ms: out.duration_ms,
                summary: if ok {
                    "宏观架构检查通过（无模块纠缠/字段泄露/浅模块违规）".to_owned()
                } else {
                    format!("发现 {} 处架构结构违规，建议从抽象层级根因重构", diags.len().max(1))
                },
                diagnostics: diags,
                command_preview: Some(preview),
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
    attach_safe_cargo_target_dir(&mut spec, worktree);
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
        spec.timeout = Duration::from_secs(150);
        attach_safe_cargo_target_dir(&mut spec, worktree);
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
    spec.timeout = Duration::from_secs(150);
    attach_safe_cargo_target_dir(&mut spec, worktree);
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
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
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
            worktree.to_path_buf(),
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
        worktree.to_path_buf(),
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
            exit_code: None,
            duration_ms: 0,
            summary: format!("命令启动失败：{code}"),
            diagnostics: Vec::new(),
            command_preview: Some(preview.to_owned()),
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
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: if out.canceled {
                        "已被新的体检请求取消".to_owned()
                    } else {
                        format!("执行超时（>{}s）", spec.timeout.as_secs())
                    },
                    diagnostics: Vec::new(),
                    command_preview: Some(preview.to_owned()),
                    truncated: out.truncated,
                };
            }
            let mut diags = parser(&out.stdout, &out.stderr, id, layer, &spec.cwd);
            let total = diags.len();
            let truncated = out.truncated || total > MAX_DIAGNOSTICS_PER_CHECK;
            diags.truncate(MAX_DIAGNOSTICS_PER_CHECK);

            let ok = out.success();
            let summary = if ok {
                if total == 0 {
                    "检查通过（退出码 0）".to_owned()
                } else {
                    format!("检查通过（退出码 0，附 {total} 条提示）")
                }
            } else if total > 0 {
                format!("检查未通过（退出码 {:?}，定位 {total} 项问题）", out.exit_code.unwrap_or(1))
            } else {
                let tail = out
                    .stderr
                    .lines()
                    .chain(out.stdout.lines())
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| truncate_msg(l, 140))
                    .unwrap_or_else(|| "命令返回非零退出码".to_owned());
                format!("检查未通过（退出码 {}）：{tail}", out.exit_code.unwrap_or(1))
            };
            CheckRunResult {
                id: id.to_owned(),
                name: name.to_owned(),
                layer,
                tier,
                status: if ok { GateStatus::Pass } else { GateStatus::Fail },
                exit_code: out.exit_code,
                duration_ms: out.duration_ms,
                summary,
                diagnostics: diags,
                command_preview: Some(preview.to_owned()),
                truncated,
            }
        }
    }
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

pub fn execute_tier_checks(
    worktree: &Path,
    tier: GateTier,
    changes: &GitChangeSnapshot,
    policy: &ProtectedPathsPolicy,
    contract: Option<&TaskContract>,
    doctor: &ToolchainDoctorReport,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> ExecutionOutcome {
    let profile = detect_repo_profile(worktree);
    let mut checks = Vec::new();

    // 1. Always run built-in L6 protected-paths & contract scope check first.
    let (protected_check, protected_violations) = run_protected_paths_check(changes, policy, contract);
    checks.push(protected_check);

    // 2. Always run built-in zero-dependency L2 circular dependency scanner.
    if !is_canceled() {
        checks.push(run_builtin_cycle_check(worktree));
    }

    // 3. Tier 1 external static gates (fast, non-compiling).
    if !is_canceled() {
        checks.push(run_gitleaks(worktree, tier, changes, doctor, is_canceled));
    }
    if !is_canceled() && (profile.has_rust || profile.has_ts_js || profile.has_python) {
        checks.push(run_deslop_please(worktree, is_canceled));
    }
    if !is_canceled() && profile.has_biome_config {
        checks.push(run_biome(worktree, &profile, doctor, is_canceled));
    }
    if !is_canceled() && profile.has_eslint_config {
        checks.push(run_eslint(worktree, &profile, doctor, is_canceled));
    }
    if !is_canceled() && profile.has_python {
        checks.push(run_ruff(worktree, doctor, is_canceled));
    }

    // 4. Tier 2 gates (typecheck, clippy, independent per-stack project tests — run in PreCommit & Full).
    if tier.is_heavy() {
        if !is_canceled() {
            if let Some(ref tsconfig) = profile.tsconfig_rel {
                checks.push(run_tsc(worktree, &profile, tsconfig, doctor, is_canceled));
            }
        }
        if !is_canceled() && profile.has_rust {
            checks.push(run_clippy(worktree, &profile, doctor, is_canceled));
        }
        if !is_canceled() {
            if let Some(js_check) = run_js_tests(worktree, &profile, tier, changes, doctor, is_canceled) {
                checks.push(js_check);
            }
        }
        if !is_canceled() && profile.has_rust {
            checks.push(run_rust_tests(worktree, &profile, doctor, is_canceled));
        }
        if !is_canceled() && profile.has_python {
            checks.push(run_python_tests(worktree, doctor, is_canceled));
        }
    }

    // 5. Tier 3 gates (merge-ready full dead-code, supply-chain security & optional E2E).
    if tier == GateTier::Full {
        if !is_canceled() && profile.has_knip_config {
            checks.push(run_knip(worktree, &profile, is_canceled));
        }
        if !is_canceled() && profile.has_rust {
            checks.push(run_cargo_machete(worktree, is_canceled));
        }
        if !is_canceled() && profile.has_rust {
            checks.push(run_cargo_deny(worktree, is_canceled));
        }
        if !is_canceled() {
            checks.push(run_trivy(worktree, is_canceled));
        }
        if !is_canceled() && profile.has_playwright_config {
            checks.push(run_playwright(worktree, &profile, is_canceled));
        }
    }

    let (coverage, overall_status, verdict_label) = summarize_checks(&checks);
    let fix_prompt = build_agent_fix_prompt(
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

pub fn summarize_checks(checks: &[CheckRunResult]) -> (CoverageSummary, OverallStatus, String) {
    let applicable = checks.len();
    let mut executed = 0usize;
    let mut missing = 0usize;
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut blocked = 0usize;

    for c in checks {
        match c.status {
            GateStatus::Pass | GateStatus::Cached => {
                executed += 1;
                passed += 1;
            }
            GateStatus::Fail => {
                executed += 1;
                failed += 1;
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
        blocked,
        coverage_pct,
    };

    let (overall, label) = if blocked > 0 {
        (OverallStatus::Blocked, format!("受阻（{blocked} 项阻断 · 覆盖 {executed}/{applicable}）"))
    } else if failed > 0 {
        (OverallStatus::Fail, format!("未通过（{failed} 项失败 · 覆盖 {executed}/{applicable}）"))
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

#[allow(clippy::too_many_arguments)]
fn build_agent_fix_prompt(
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
    let sha_short = changes
        .head_sha
        .as_deref()
        .map(|s| &s[..s.len().min(8)])
        .unwrap_or("unborn");
    lines.push(format!(
        "【Helm 确定性治理报告】状态：{overall:?} | HEAD: `{sha_short}` | 覆盖：{}/{} 项（未装工具 {} 项）",
        coverage.executed, coverage.applicable, coverage.missing
    ));

    if let Some(c) = contract {
        lines.push(format!(
            "当前任务合同：`{}` — {}（摘要 `{}`）",
            c.task_id,
            c.title,
            &c.contract_digest[..c.contract_digest.len().min(12)]
        ));
        if !c.allowed_paths.is_empty() {
            lines.push(format!("允许修改路径：{}", c.allowed_paths.join(", ")));
        }
    }

    if !violations.is_empty() {
        lines.push(String::new());
        lines.push("## 审写分离阻断（严禁绕过）".to_owned());
        lines.push("以下改动触碰了受保护治理文件或超出任务合同范围，请恢复这些文件或先请求人工明确批准：".to_owned());
        for v in violations.iter().take(12) {
            lines.push(format!("- `{}` ({:?}, {})", v.path, v.reason, v.source));
        }
    }

    let mut diag_count = 0usize;
    let mut seen = BTreeSet::new();
    let cap = policy.max_diagnostics_in_prompt.clamp(5, 60);
    let mut diag_lines = Vec::new();
    for check in checks {
        if check.status != GateStatus::Fail && check.status != GateStatus::Blocked {
            continue;
        }
        if check.diagnostics.is_empty() {
            diag_lines.push(format!("- [{:?}][{}] {}", check.layer, check.id, check.summary));
            diag_count += 1;
        } else {
            for d in &check.diagnostics {
                if diag_count >= cap {
                    break;
                }
                let loc = match (&d.file, d.line) {
                    (Some(f), Some(l)) => format!("{f}:{l}"),
                    (Some(f), None) => f.clone(),
                    _ => check.id.clone(),
                };
                let rule = d.rule_id.as_deref().unwrap_or("");
                let key = format!("{loc}|{rule}|{}", d.message);
                if !seen.insert(key) {
                    continue;
                }
                let rule_part = if rule.is_empty() {
                    String::new()
                } else {
                    format!(" ({rule})")
                };
                diag_lines.push(format!("- [{:?}] `{loc}`{rule_part}: {}", d.layer, d.message));
                diag_count += 1;
            }
        }
    }

    if !diag_lines.is_empty() {
        lines.push(String::new());
        lines.push("## 需从根因修复的确定性问题".to_owned());
        lines.extend(diag_lines);
    }

    lines.push(String::new());
    lines.push("## 约束要求".to_owned());
    lines.push("- 禁止通过修改检查规则、放宽白名单、删减测试断言或注释规则来消除报错。".to_owned());
    if let Some(ref review) = doctor.docs.review_md_path {
        lines.push(format!("- 修复完成后请按 `{review}` 的评审标准自检并重新运行门禁验证。"));
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
