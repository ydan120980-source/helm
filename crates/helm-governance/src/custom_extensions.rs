//! Dual-track governance extensions:
//! - Track 1: Reusable custom check rules (`CustomCheckRule`), merged from Helm's per-project
//!   app-data store and optional repo `.helm/checks.json`, gated by content-hashed explicit
//!   human trust (`trusted == true`) before execution.
//! - Track 2: Live Agent check reports (`AgentCheckReport`), persisted per project and merged
//!   natively into the Governance view with automatic stale-HEAD detection.

use crate::contract::{atomic_write_json, safe_project_dir};
use crate::models::{
    now_iso, AgentCheckReport, AgentCheckReportInput, CheckRunResult, CustomCheckRule,
    CustomCheckRuleInput, FailureKind, GateStatus, GateTier, GovernanceLayer,
};
use crate::policy::normalize_repo_rel_path;
use crate::runner::{run_command, RunSpec};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const CUSTOM_RULES_FILE: &str = "custom-checks.json";
const CUSTOM_RULE_TRUST_FILE: &str = "custom-check-trust.json";
const AGENT_REPORTS_FILE: &str = "agent-check-reports.json";
pub const REPO_CUSTOM_CHECKS_REL: &str = ".helm/checks.json";

const MAX_CUSTOM_RULES: usize = 32;
const MAX_AGENT_REPORTS: usize = 64;
const MAX_COMMAND_LEN: usize = 512;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomRuleStore {
    #[serde(default)]
    rules: Vec<CustomCheckRule>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomRuleTrustEntry {
    command_sha256: String,
    trusted: bool,
    #[serde(default)]
    enabled: Option<bool>,
    updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomRuleTrustStore {
    #[serde(default)]
    entries: BTreeMap<String, CustomRuleTrustEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentReportStore {
    #[serde(default)]
    reports: Vec<AgentCheckReport>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepoChecksFile {
    #[serde(default)]
    checks: Vec<CustomCheckRuleInput>,
    #[serde(default)]
    rules: Vec<CustomCheckRuleInput>,
}

fn sanitize_slug(raw: &str, fallback_prefix: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace() || ch == '.') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        let mut h = Sha256::new();
        h.update(raw.as_bytes());
        format!("{fallback_prefix}-{}", &format!("{:x}", h.finalize())[..8])
    } else {
        trimmed
    }
}

fn rule_command_hash(command: &str, cwd_rel: Option<&str>) -> String {
    let mut h = Sha256::new();
    h.update(command.trim().as_bytes());
    h.update(b"\0");
    h.update(cwd_rel.unwrap_or("").trim().as_bytes());
    format!("{:x}", h.finalize())
}

fn rules_path(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    Ok(safe_project_dir(data_root, project_id)?.join(CUSTOM_RULES_FILE))
}

fn trust_path(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    Ok(safe_project_dir(data_root, project_id)?.join(CUSTOM_RULE_TRUST_FILE))
}

fn reports_path(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    Ok(safe_project_dir(data_root, project_id)?.join(AGENT_REPORTS_FILE))
}

fn load_store_rules(data_root: &Path, project_id: &str) -> Vec<CustomCheckRule> {
    let Ok(path) = rules_path(data_root, project_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<CustomRuleStore>(&raw)
        .map(|s| s.rules)
        .unwrap_or_default()
}

fn load_trust_store(data_root: &Path, project_id: &str) -> CustomRuleTrustStore {
    let Ok(path) = trust_path(data_root, project_id) else {
        return CustomRuleTrustStore::default();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return CustomRuleTrustStore::default();
    };
    serde_json::from_str::<CustomRuleTrustStore>(&raw).unwrap_or_default()
}

fn load_repo_rules(worktree: &Path) -> Vec<CustomCheckRule> {
    let path = worktree.join(REPO_CUSTOM_CHECKS_REL);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return Vec::new();
    };
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 128 * 1024 {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<RepoChecksFile>(&raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in parsed.checks.into_iter().chain(parsed.rules.into_iter()) {
        if let Ok(mut rule) = normalize_rule_input(item, "repo_config") {
            rule.trusted = false;
            out.push(rule);
        }
        if out.len() >= MAX_CUSTOM_RULES {
            break;
        }
    }
    out
}

fn normalize_rule_input(input: CustomCheckRuleInput, source: &str) -> Result<CustomCheckRule, String> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err("CUSTOM_CHECK_NAME_EMPTY".to_owned());
    }
    let command = input.command.trim().to_owned();
    if command.is_empty() || command.len() > MAX_COMMAND_LEN || command.contains('\0') || command.contains('\n') || command.contains('\r') {
        return Err("CUSTOM_CHECK_COMMAND_INVALID".to_owned());
    }
    let cwd_rel = match input.cwd_rel.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(rel) => Some(normalize_repo_rel_path(rel).ok_or_else(|| "CUSTOM_CHECK_CWD_INVALID".to_owned())?),
        None => None,
    };
    let id_seed = input.id.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&name);
    let id = sanitize_slug(id_seed, "check");
    let timeout_sec = input.timeout_sec.unwrap_or(30).clamp(5, 180);
    let registered_by = input
        .registered_by
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(if source == "repo_config" { "repo" } else { "agent" })
        .to_owned();

    Ok(CustomCheckRule {
        id,
        name,
        layer: input.layer.unwrap_or(GovernanceLayer::L2),
        tier: input.tier.unwrap_or(GateTier::PreCommit),
        command,
        cwd_rel,
        timeout_sec,
        description: input.description.unwrap_or_default().trim().to_owned(),
        registered_by,
        source: source.to_owned(),
        enabled: input.enabled.unwrap_or(true),
        trusted: false,
        updated_at: now_iso(),
    })
}

/// Loads all custom check rules for a project (Helm app-data store + repo `.helm/checks.json`),
/// applying content-hashed explicit human trust records. Any change to a rule's command or cwd
/// automatically revokes trust until re-approved by the user.
pub fn load_custom_check_rules(
    data_root: &Path,
    project_id: &str,
    worktree: &Path,
) -> Vec<CustomCheckRule> {
    let trust_store = load_trust_store(data_root, project_id);
    let mut by_id: BTreeMap<String, CustomCheckRule> = BTreeMap::new();

    for mut rule in load_repo_rules(worktree) {
        let hash = rule_command_hash(&rule.command, rule.cwd_rel.as_deref());
        if let Some(t) = trust_store.entries.get(&rule.id) {
            rule.trusted = t.trusted && t.command_sha256 == hash;
            if let Some(en) = t.enabled {
                rule.enabled = en;
            }
        } else {
            rule.trusted = false;
        }
        by_id.insert(rule.id.clone(), rule);
    }

    for mut rule in load_store_rules(data_root, project_id) {
        let hash = rule_command_hash(&rule.command, rule.cwd_rel.as_deref());
        if let Some(t) = trust_store.entries.get(&rule.id) {
            rule.trusted = t.trusted && t.command_sha256 == hash;
            if let Some(en) = t.enabled {
                rule.enabled = en;
            }
        } else {
            rule.trusted = false;
        }
        by_id.insert(rule.id.clone(), rule);
    }

    by_id.into_values().collect()
}

fn with_project_ext_lock<T>(
    data_root: &Path,
    project_id: &str,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let dir = safe_project_dir(data_root, project_id)?;
    fs::create_dir_all(&dir).map_err(|e| format!("CUSTOM_CHECK_LOCK_DIR: {e}"))?;
    let lock_path = dir.join(".custom-extensions.lock");
    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| format!("CUSTOM_CHECK_LOCK_OPEN: {e}"))?;
    lock_file
        .lock()
        .map_err(|e| format!("CUSTOM_CHECK_LOCK_ACQUIRE: {e}"))?;
    let res = f();
    drop(lock_file);
    res
}

fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        return (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            let bytes = rest.as_bytes();
            if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                return PathBuf::from(rest);
            }
        }
    }
    path.to_path_buf()
}

fn resolve_safe_custom_cwd(worktree: &Path, cwd_rel: Option<&str>) -> Result<PathBuf, String> {
    let root_real = fs::canonicalize(worktree)
        .map_err(|_| "工作树根目录不存在".to_owned())?;
    let Some(rel) = cwd_rel.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(strip_windows_verbatim_prefix(&root_real));
    };
    let mut cur = root_real.clone();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(seg) => {
                cur = cur.join(seg);
                let meta = fs::symlink_metadata(&cur)
                    .map_err(|_| format!("自定义检查工作目录不存在：{rel}"))?;
                if is_symlink_or_reparse(&meta) {
                    return Err(format!("自定义检查工作目录包含符号链接或映射目录，已拒绝执行：{rel}"));
                }
                if !meta.is_dir() {
                    return Err(format!("自定义检查工作目录不是有效目录：{rel}"));
                }
            }
            _ => return Err(format!("自定义检查工作目录超出工作树边界：{rel}")),
        }
    }
    let resolved = fs::canonicalize(&cur)
        .map_err(|_| format!("无法解析自定义检查工作目录：{rel}"))?;
    if !resolved.starts_with(&root_real) {
        return Err(format!("自定义检查工作目录超出工作树边界：{rel}"));
    }
    Ok(strip_windows_verbatim_prefix(&resolved))
}

/// Creates or updates a custom check rule in Helm's per-project store.
/// Always forces `trusted = false` on creation or command change so Agents can never
/// self-approve arbitrary command execution.
pub fn upsert_custom_check_rule(
    data_root: &Path,
    project_id: &str,
    input: CustomCheckRuleInput,
) -> Result<CustomCheckRule, String> {
    let mut rule = normalize_rule_input(input, "helm_store")?;
    with_project_ext_lock(data_root, project_id, || {
        let mut rules = load_store_rules(data_root, project_id);
        let trust_store = load_trust_store(data_root, project_id);
        let hash = rule_command_hash(&rule.command, rule.cwd_rel.as_deref());
        // Preserve prior trust ONLY if the exact command+cwd hash already has human approval.
        rule.trusted = trust_store
            .entries
            .get(&rule.id)
            .is_some_and(|t| t.trusted && t.command_sha256 == hash);

        if let Some(slot) = rules.iter_mut().find(|r| r.id == rule.id) {
            *slot = rule.clone();
        } else {
            if rules.len() >= MAX_CUSTOM_RULES {
                return Err("CUSTOM_CHECK_LIMIT_REACHED".to_owned());
            }
            rules.push(rule.clone());
        }
        atomic_write_json(&rules_path(data_root, project_id)?, &CustomRuleStore { rules })?;
        Ok(rule)
    })
}

/// Explicitly approves/revokes human trust (and optional enabled toggle) for a custom check rule,
/// pinned to the SHA-256 hash of its current command and relative cwd.
pub fn set_custom_check_rule_trust(
    data_root: &Path,
    project_id: &str,
    worktree: &Path,
    rule_id: &str,
    trusted: bool,
    enabled: Option<bool>,
) -> Result<CustomCheckRule, String> {
    with_project_ext_lock(data_root, project_id, || {
        let rules = load_custom_check_rules(data_root, project_id, worktree);
        let mut target = rules
            .into_iter()
            .find(|r| r.id == rule_id)
            .ok_or_else(|| "CUSTOM_CHECK_NOT_FOUND".to_owned())?;

        let hash = rule_command_hash(&target.command, target.cwd_rel.as_deref());
        let mut trust_store = load_trust_store(data_root, project_id);
        let final_enabled = enabled.unwrap_or(target.enabled);
        trust_store.entries.insert(
            target.id.clone(),
            CustomRuleTrustEntry {
                command_sha256: hash,
                trusted,
                enabled: Some(final_enabled),
                updated_at: now_iso(),
            },
        );
        atomic_write_json(&trust_path(data_root, project_id)?, &trust_store)?;
        target.trusted = trusted;
        target.enabled = final_enabled;
        Ok(target)
    })
}

pub fn delete_custom_check_rule(
    data_root: &Path,
    project_id: &str,
    rule_id: &str,
) -> Result<bool, String> {
    with_project_ext_lock(data_root, project_id, || {
        let mut rules = load_store_rules(data_root, project_id);
        let before = rules.len();
        rules.retain(|r| r.id != rule_id);
        let removed = rules.len() != before;
        if removed {
            atomic_write_json(&rules_path(data_root, project_id)?, &CustomRuleStore { rules })?;
        }
        let mut trust_store = load_trust_store(data_root, project_id);
        if trust_store.entries.remove(rule_id).is_some() {
            atomic_write_json(&trust_path(data_root, project_id)?, &trust_store)?;
        }
        Ok(removed)
    })
}

fn tier_includes(run_tier: GateTier, rule_tier: GateTier) -> bool {
    match run_tier {
        GateTier::Quick => matches!(rule_tier, GateTier::Quick),
        GateTier::PreCommit => matches!(rule_tier, GateTier::Quick | GateTier::PreCommit),
        GateTier::Full => true,
    }
}

pub fn select_runnable_custom_rules(
    data_root: &Path,
    project_id: &str,
    worktree: &Path,
    tier: GateTier,
) -> Vec<CustomCheckRule> {
    load_custom_check_rules(data_root, project_id, worktree)
        .into_iter()
        .filter(|r| r.enabled && r.trusted && tier_includes(tier, r.tier))
        .collect()
}

pub fn run_custom_check_rule(
    worktree: &Path,
    rule: &CustomCheckRule,
    is_canceled: &(dyn Fn() -> bool + Sync),
) -> CheckRunResult {
    let check_id = format!("custom:{}", rule.id);
    if !rule.trusted {
        return CheckRunResult {
            id: check_id,
            name: rule.name.clone(),
            layer: rule.layer,
            tier: rule.tier,
            status: GateStatus::NotRun,
            failure_kind: Some(FailureKind::UntrustedWorkspace),
            exit_code: None,
            duration_ms: 0,
            summary: "自定义检查尚未经过人工信任确认，已跳过执行".to_owned(),
            diagnostics: Vec::new(),
            command_preview: Some(rule.command.clone()),
            raw_output: None,
            truncated: false,
        };
    }

    let cwd = match resolve_safe_custom_cwd(worktree, rule.cwd_rel.as_deref()) {
        Ok(dir) => dir,
        Err(reason) => {
            return CheckRunResult {
                id: check_id,
                name: rule.name.clone(),
                layer: rule.layer,
                tier: rule.tier,
                status: GateStatus::Fail,
                failure_kind: Some(FailureKind::EnvironmentBlocked),
                exit_code: None,
                duration_ms: 0,
                summary: reason,
                diagnostics: Vec::new(),
                command_preview: Some(rule.command.clone()),
                raw_output: None,
                truncated: false,
            };
        }
    };

    #[cfg(windows)]
    let mut spec = RunSpec::windows_shell(rule.command.clone(), cwd);
    #[cfg(not(windows))]
    let mut spec = RunSpec::new(
        PathBuf::from("/bin/sh"),
        vec!["-c".to_owned(), rule.command.clone()],
        cwd,
    );
    spec.timeout = Duration::from_secs(rule.timeout_sec.clamp(5, 180));
    spec.max_output_bytes = 256 * 1024;

    match run_command(&spec, is_canceled) {
        Ok(out) => {
            if out.canceled {
                return CheckRunResult {
                    id: check_id,
                    name: rule.name.clone(),
                    layer: rule.layer,
                    tier: rule.tier,
                    status: GateStatus::NotRun,
                    failure_kind: Some(FailureKind::Canceled),
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: "检查已取消".to_owned(),
                    diagnostics: Vec::new(),
                    command_preview: Some(rule.command.clone()),
                    raw_output: None,
                    truncated: out.truncated,
                };
            }
            let combined = format!("{}\n{}", out.stdout.trim(), out.stderr.trim()).trim().to_owned();
            let raw_preview = if combined.is_empty() {
                None
            } else {
                Some(combined.chars().take(6000).collect::<String>())
            };
            if out.timed_out {
                return CheckRunResult {
                    id: check_id,
                    name: rule.name.clone(),
                    layer: rule.layer,
                    tier: rule.tier,
                    status: GateStatus::Fail,
                    failure_kind: Some(FailureKind::Timeout),
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: format!("自定义检查超时（{}s）", rule.timeout_sec),
                    diagnostics: Vec::new(),
                    command_preview: Some(rule.command.clone()),
                    raw_output: raw_preview,
                    truncated: out.truncated,
                };
            }
            if out.success() {
                let first_line = out
                    .stdout
                    .lines()
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("自定义检查通过");
                CheckRunResult {
                    id: check_id,
                    name: rule.name.clone(),
                    layer: rule.layer,
                    tier: rule.tier,
                    status: GateStatus::Pass,
                    failure_kind: None,
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: first_line.chars().take(160).collect(),
                    diagnostics: Vec::new(),
                    command_preview: Some(rule.command.clone()),
                    raw_output: raw_preview,
                    truncated: out.truncated,
                }
            } else {
                let headline = out
                    .stderr
                    .lines()
                    .chain(out.stdout.lines())
                    .map(str::trim)
                    .find(|l| !l.is_empty())
                    .unwrap_or("自定义检查返回非零退出码");
                CheckRunResult {
                    id: check_id,
                    name: rule.name.clone(),
                    layer: rule.layer,
                    tier: rule.tier,
                    status: GateStatus::Fail,
                    failure_kind: Some(FailureKind::CodeDefect),
                    exit_code: out.exit_code,
                    duration_ms: out.duration_ms,
                    summary: format!(
                        "未通过（退出码 {}）：{}",
                        out.exit_code.unwrap_or(-1),
                        headline.chars().take(140).collect::<String>()
                    ),
                    diagnostics: Vec::new(),
                    command_preview: Some(rule.command.clone()),
                    raw_output: raw_preview,
                    truncated: out.truncated,
                }
            }
        }
        Err(err) => CheckRunResult {
            id: check_id,
            name: rule.name.clone(),
            layer: rule.layer,
            tier: rule.tier,
            status: GateStatus::Fail,
            failure_kind: Some(FailureKind::EnvironmentBlocked),
            exit_code: None,
            duration_ms: 0,
            summary: format!("无法启动自定义检查：{err}"),
            diagnostics: Vec::new(),
            command_preview: Some(rule.command.clone()),
            raw_output: None,
            truncated: false,
        },
    }
}

pub fn load_agent_check_reports(
    data_root: &Path,
    project_id: &str,
    worktree_id: Option<&str>,
    current_head_sha: Option<&str>,
) -> Vec<AgentCheckReport> {
    let Ok(path) = reports_path(data_root, project_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut reports = serde_json::from_str::<AgentReportStore>(&raw)
        .map(|s| s.reports)
        .unwrap_or_default();

    reports.retain(|r| {
        worktree_id.is_none() || r.worktree_id.is_none() || r.worktree_id.as_deref() == worktree_id
    });
    for r in &mut reports {
        r.stale = match (r.head_sha.as_deref(), current_head_sha) {
            (Some(rep), Some(cur)) if !rep.is_empty() && !cur.is_empty() => rep != cur,
            _ => false,
        };
    }
    reports.sort_by(|a, b| a.resolved.cmp(&b.resolved).then_with(|| b.reported_at.cmp(&a.reported_at)));
    reports
}

pub fn upsert_agent_check_report(
    data_root: &Path,
    project_id: &str,
    input: AgentCheckReportInput,
) -> Result<AgentCheckReport, String> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err("AGENT_REPORT_NAME_EMPTY".to_owned());
    }
    let summary = input.summary.trim().to_owned();
    if summary.is_empty() {
        return Err("AGENT_REPORT_SUMMARY_EMPTY".to_owned());
    }
    let id_seed = input.id.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&name);
    let id = sanitize_slug(id_seed, "report");
    let source_agent = input
        .source_agent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("agent")
        .to_owned();

    let report = AgentCheckReport {
        id: id.clone(),
        project_id: project_id.to_owned(),
        worktree_id: input.worktree_id.filter(|s| !s.trim().is_empty()),
        name,
        layer: input.layer.unwrap_or(GovernanceLayer::L2),
        status: input.status.unwrap_or(GateStatus::Fail),
        summary,
        diagnostics: input.diagnostics.into_iter().take(40).collect(),
        source_agent,
        head_sha: input.head_sha.filter(|s| !s.trim().is_empty()),
        stale: false,
        suggested_action: input.suggested_action.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
        resolved: false,
        reported_at: now_iso(),
    };

    with_project_ext_lock(data_root, project_id, || {
        let path = reports_path(data_root, project_id)?;
        let mut store: AgentReportStore = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        if let Some(slot) = store.reports.iter_mut().find(|r| r.id == id) {
            *slot = report.clone();
        } else {
            store.reports.insert(0, report.clone());
            store.reports.truncate(MAX_AGENT_REPORTS);
        }
        atomic_write_json(&path, &store)?;
        Ok(report)
    })
}

pub fn resolve_agent_check_report(
    data_root: &Path,
    project_id: &str,
    report_id: &str,
    resolved: bool,
) -> Result<Option<AgentCheckReport>, String> {
    with_project_ext_lock(data_root, project_id, || {
        let path = reports_path(data_root, project_id)?;
        let mut store: AgentReportStore = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let mut updated = None;
        for r in &mut store.reports {
            if r.id == report_id {
                r.resolved = resolved;
                updated = Some(r.clone());
                break;
            }
        }
        if updated.is_some() {
            atomic_write_json(&path, &store)?;
        }
        Ok(updated)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helm-gov-ext-{tag}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn custom_check_rule_requires_explicit_human_trust_and_revokes_on_command_change() {
        let root = tmp_dir("trust");
        let data = root.join("data");
        let repo = root.join("repo");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&repo).unwrap();

        let created = upsert_custom_check_rule(
            &data,
            "proj-1",
            CustomCheckRuleInput {
                id: Some("pure-push-guard".to_owned()),
                name: "纯源码推送校验".to_owned(),
                layer: Some(GovernanceLayer::L1),
                tier: Some(GateTier::PreCommit),
                command: "echo ok".to_owned(),
                cwd_rel: None,
                timeout_sec: Some(15),
                description: "防止内部文件泄漏".to_owned().into(),
                registered_by: Some("antigravity".to_owned()),
                enabled: Some(true),
            },
        )
        .unwrap();
        assert!(!created.trusted, "agent-registered check must default untrusted");
        assert!(select_runnable_custom_rules(&data, "proj-1", &repo, GateTier::PreCommit).is_empty());

        let approved = set_custom_check_rule_trust(&data, "proj-1", &repo, "pure-push-guard", true, Some(true)).unwrap();
        assert!(approved.trusted);
        assert_eq!(select_runnable_custom_rules(&data, "proj-1", &repo, GateTier::PreCommit).len(), 1);

        // Modifying command must automatically revoke trust.
        let modified = upsert_custom_check_rule(
            &data,
            "proj-1",
            CustomCheckRuleInput {
                id: Some("pure-push-guard".to_owned()),
                name: "纯源码推送校验".to_owned(),
                layer: Some(GovernanceLayer::L1),
                tier: Some(GateTier::PreCommit),
                command: "echo tampered".to_owned(),
                cwd_rel: None,
                timeout_sec: Some(15),
                description: None,
                registered_by: Some("agent".to_owned()),
                enabled: Some(true),
            },
        )
        .unwrap();
        assert!(!modified.trusted, "command modification must auto-revoke trust");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn agent_check_report_persists_marks_stale_head_and_resolves() {
        let root = tmp_dir("reports");
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();

        let rep = upsert_agent_check_report(
            &data,
            "proj-2",
            AgentCheckReportInput {
                id: Some("a11y-contrast".to_owned()),
                worktree_id: Some("wt-main".to_owned()),
                name: "深色按钮对比度审计".to_owned(),
                layer: Some(GovernanceLayer::L2),
                status: Some(GateStatus::Fail),
                summary: "顶栏图标对比度低于 4.5:1".to_owned(),
                diagnostics: Vec::new(),
                source_agent: Some("claude".to_owned()),
                head_sha: Some("aaa1111".to_owned()),
                suggested_action: Some("调亮深色前景色".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(rep.id, "a11y-contrast");

        let loaded = load_agent_check_reports(&data, "proj-2", Some("wt-main"), Some("bbb2222"));
        assert_eq!(loaded.len(), 1);
        assert!(loaded[0].stale, "report from older head_sha must be flagged stale");

        let resolved = resolve_agent_check_report(&data, "proj-2", "a11y-contrast", true).unwrap().unwrap();
        assert!(resolved.resolved);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trusted_custom_check_executes_real_shell_commands_in_repo_and_blocks_junction_cwd() {
        let root = tmp_dir("exec");
        let data = root.join("data");
        let repo = root.join("repo");
        let sub = repo.join("sub");
        let outside = root.join("outside");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(repo.join("root-sentinel.txt"), "HELM_ROOT_OK").unwrap();
        fs::write(sub.join("sub-sentinel.txt"), "HELM_SUB_OK").unwrap();

        upsert_custom_check_rule(
            &data,
            "proj-exec",
            CustomCheckRuleInput {
                id: Some("root-read".to_owned()),
                name: "Read Root Sentinel".to_owned(),
                layer: Some(GovernanceLayer::L2),
                tier: Some(GateTier::Quick),
                command: r#"node -e "const fs=require('fs'); console.log(fs.readFileSync('root-sentinel.txt','utf8').trim())""#.to_owned(),
                cwd_rel: None,
                timeout_sec: Some(15),
                description: None,
                registered_by: Some("user".to_owned()),
                enabled: Some(true),
            },
        )
        .unwrap();
        let trusted_root = set_custom_check_rule_trust(&data, "proj-exec", &repo, "root-read", true, Some(true)).unwrap();
        let res_root = run_custom_check_rule(&repo, &trusted_root, &|| false);
        assert_eq!(res_root.status, GateStatus::Pass, "root repo file read must pass: {:?}", res_root);
        let root_out = res_root.raw_output.as_deref().unwrap_or("");
        assert!(root_out.contains("HELM_ROOT_OK"), "must read repo file in real cwd: {root_out}");
        assert!(
            !root_out.contains("Defaulting to Windows directory"),
            "cmd.exe must never receive \\\\?\\ verbatim prefix: {root_out}"
        );

        upsert_custom_check_rule(
            &data,
            "proj-exec",
            CustomCheckRuleInput {
                id: Some("sub-read".to_owned()),
                name: "Read Subdir Sentinel".to_owned(),
                layer: Some(GovernanceLayer::L2),
                tier: Some(GateTier::Quick),
                command: r#"node -e "const fs=require('fs'); console.log(fs.readFileSync('sub-sentinel.txt','utf8').trim())""#.to_owned(),
                cwd_rel: Some("sub".to_owned()),
                timeout_sec: Some(15),
                description: None,
                registered_by: Some("user".to_owned()),
                enabled: Some(true),
            },
        )
        .unwrap();
        let trusted_sub = set_custom_check_rule_trust(&data, "proj-exec", &repo, "sub-read", true, Some(true)).unwrap();
        let res_sub = run_custom_check_rule(&repo, &trusted_sub, &|| false);
        assert_eq!(res_sub.status, GateStatus::Pass, "subdir file read must pass: {:?}", res_sub);
        assert!(res_sub.raw_output.as_deref().unwrap_or("").contains("HELM_SUB_OK"));

        // Windows Junction escape guard: cwd_rel pointing to an external directory junction must be refused
        #[cfg(windows)]
        {
            let link_path = repo.join("escape-link");
            let mk = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link_path)
                .arg(&outside)
                .output()
                .unwrap();
            assert!(mk.status.success(), "mklink /J failed: {:?}", mk);

            upsert_custom_check_rule(
                &data,
                "proj-exec",
                CustomCheckRuleInput {
                    id: Some("junction-escape".to_owned()),
                    name: "Junction Escape".to_owned(),
                    layer: Some(GovernanceLayer::L2),
                    tier: Some(GateTier::Quick),
                    command: "echo should_not_run".to_owned(),
                    cwd_rel: Some("escape-link".to_owned()),
                    timeout_sec: Some(15),
                    description: None,
                    registered_by: Some("user".to_owned()),
                    enabled: Some(true),
                },
            )
            .unwrap();
            let trusted_junc = set_custom_check_rule_trust(&data, "proj-exec", &repo, "junction-escape", true, Some(true)).unwrap();
            let res_junc = run_custom_check_rule(&repo, &trusted_junc, &|| false);
            assert_eq!(res_junc.status, GateStatus::Fail);
            assert_eq!(res_junc.failure_kind, Some(FailureKind::EnvironmentBlocked));
            assert!(res_junc.summary.contains("符号链接") || res_junc.summary.contains("映射目录"));
            let _ = fs::remove_dir(&link_path);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn concurrent_custom_check_upserts_preserve_all_rules_under_file_lock() {
        let root = tmp_dir("concurrent");
        let data = std::sync::Arc::new(root.join("data"));
        let repo = root.join("repo");
        fs::create_dir_all(&*data).unwrap();
        fs::create_dir_all(&repo).unwrap();

        let mut handles = Vec::new();
        for i in 0..8 {
            let d = std::sync::Arc::clone(&data);
            handles.push(std::thread::spawn(move || {
                upsert_custom_check_rule(
                    &d,
                    "proj-conc",
                    CustomCheckRuleInput {
                        id: Some(format!("rule-{i}")),
                        name: format!("Rule {i}"),
                        layer: Some(GovernanceLayer::L2),
                        tier: Some(GateTier::Quick),
                        command: format!("echo {i}"),
                        cwd_rel: None,
                        timeout_sec: Some(15),
                        description: None,
                        registered_by: Some("agent".to_owned()),
                        enabled: Some(true),
                    },
                )
                .unwrap();
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let rules = load_custom_check_rules(&data, "proj-conc", &repo);
        assert_eq!(rules.len(), 8, "all 8 concurrent rules must survive without races");
        let _ = fs::remove_dir_all(&root);
    }
}
