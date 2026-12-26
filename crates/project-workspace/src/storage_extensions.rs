//! Dual-track storage & artifact extensions:
//! - Track 1: Reusable per-project custom artifact rules (`CustomArtifactRule`).
//! - Track 2: Live Agent deep-scan storage findings (`AgentStorageFinding`).
//!
//! Both tracks fuse natively into `StorageScanResult` using live disk measurement,
//! symlink/boundary guards, zero-Git-tracked-files verification, and process-in-use detection.

use super::paths::{is_sensitive_path, now_iso};
use super::storage::{
    artifact_id_for_extension, clean_artifact_target, clean_validated_custom_dir, display_path,
    inspect_projects_storage_with_caches, is_forbidden_custom_artifact_root,
    measure_custom_dir_for_extension, recompute_storage_totals, reject_absolute_or_leading_sep,
    ArtifactCategory, ArtifactEntry, CleanArtifactItemResult, CleanItemStatus, SharedCacheInfo,
    StorageProjectInput, StorageScanResult,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static STORAGE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

const RULES_FILE: &str = "custom-artifact-rules.json";
const FINDINGS_FILE: &str = "agent-storage-findings.json";
const MAX_RULES_PER_PROJECT: usize = 32;
const MAX_FINDINGS_PER_PROJECT: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomArtifactRule {
    pub id: String,
    pub project_id: String,
    pub rel_path: String,
    pub category: ArtifactCategory,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_registered_by")]
    pub registered_by: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomArtifactRuleInput {
    #[serde(default)]
    pub id: Option<String>,
    pub rel_path: String,
    #[serde(default)]
    pub category: Option<ArtifactCategory>,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub registered_by: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStorageFinding {
    pub id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_id: Option<String>,
    pub rel_path: String,
    pub category: ArtifactCategory,
    pub title: String,
    pub reason: String,
    #[serde(default = "default_risk_level")]
    pub risk_level: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clean_command_preview: Option<String>,
    #[serde(default = "default_registered_by")]
    pub source_agent: String,
    #[serde(default)]
    pub resolved: bool,
    pub reported_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStorageFindingInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub worktree_id: Option<String>,
    pub rel_path: String,
    #[serde(default)]
    pub category: Option<ArtifactCategory>,
    pub title: String,
    pub reason: String,
    #[serde(default)]
    pub risk_level: Option<String>,
    #[serde(default)]
    pub clean_command_preview: Option<String>,
    #[serde(default)]
    pub source_agent: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleStore {
    #[serde(default)]
    rules: Vec<CustomArtifactRule>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FindingStore {
    #[serde(default)]
    findings: Vec<AgentStorageFinding>,
}

fn default_registered_by() -> String {
    "agent".to_owned()
}

fn default_risk_level() -> String {
    "safe".to_owned()
}

fn default_true() -> bool {
    true
}

fn safe_project_dir(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    let clean = project_id.trim();
    if clean.is_empty()
        || clean.len() > 128
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("STORAGE_EXT_PROJECT_ID_INVALID".to_owned());
    }
    Ok(data_root.join("storage-extensions").join(clean))
}

fn with_storage_ext_lock<T>(
    data_root: &Path,
    project_id: &str,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let dir = safe_project_dir(data_root, project_id)?;
    fs::create_dir_all(&dir).map_err(|e| format!("STORAGE_EXT_IO: {e}"))?;
    let lock_path = dir.join(".storage-extensions.lock");
    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| format!("STORAGE_EXT_LOCK: {e}"))?;
    lock_file
        .lock()
        .map_err(|e| format!("STORAGE_EXT_LOCK: {e}"))?;
    let res = f();
    drop(lock_file);
    res
}

fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("STORAGE_EXT_IO: {e}"))?;
    }
    let body = serde_json::to_vec_pretty(value).map_err(|e| format!("STORAGE_EXT_JSON: {e}"))?;
    let pid = std::process::id();
    let seq = STORAGE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(format!(".tmp.{pid}.{seq}"));
    let tmp = PathBuf::from(tmp_os);

    let write_res = (|| -> Result<(), String> {
        let mut handle = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|e| format!("STORAGE_EXT_IO: {e}"))?;
        handle
            .write_all(&body)
            .map_err(|e| format!("STORAGE_EXT_IO: {e}"))?;
        handle
            .sync_all()
            .map_err(|e| format!("STORAGE_EXT_IO: {e}"))?;
        drop(handle);

        #[cfg(windows)]
        {
            for attempt in 0..6u64 {
                match fs::rename(&tmp, path) {
                    Ok(()) => return Ok(()),
                    Err(err)
                        if matches!(err.raw_os_error(), Some(5 | 32 | 33)) && attempt < 5 =>
                    {
                        std::thread::sleep(Duration::from_millis(12 * (attempt + 1)));
                    }
                    Err(err) => return Err(format!("STORAGE_EXT_IO: {err}")),
                }
            }
            Err("STORAGE_EXT_IO: rename retry exhausted".to_owned())
        }
        #[cfg(not(windows))]
        {
            fs::rename(&tmp, path).map_err(|e| format!("STORAGE_EXT_IO: {e}"))
        }
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

fn sanitize_slug(raw: &str, prefix: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch == '/' || ch == '.' || ch.is_whitespace())
            && !out.is_empty()
            && !prev_dash
        {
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
        format!("{prefix}-{}", &format!("{:x}", h.finalize())[..8])
    } else {
        trimmed
    }
}

pub fn normalize_custom_artifact_rel_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("STORAGE_REL_PATH_EMPTY".to_owned());
    }
    if reject_absolute_or_leading_sep(trimmed) {
        return Err("STORAGE_REL_PATH_OUTSIDE_WORKTREE".to_owned());
    }
    let clean = trimmed.replace('\\', "/");
    let clean = clean.trim_end_matches('/');
    if clean.is_empty() || is_sensitive_path(clean) {
        return Err("STORAGE_REL_PATH_PROTECTED".to_owned());
    }
    let mut segs = Vec::new();
    for comp in Path::new(clean).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy().to_string();
                if s == ".git" || s == ".svn" || s == ".hg" {
                    return Err("STORAGE_REL_PATH_VCS".to_owned());
                }
                segs.push(s);
            }
            _ => return Err("STORAGE_REL_PATH_OUTSIDE_WORKTREE".to_owned()),
        }
    }
    if segs.is_empty() || segs.len() > 5 {
        return Err("STORAGE_REL_PATH_DEPTH".to_owned());
    }
    if is_forbidden_custom_artifact_root(&segs[0]) {
        return Err("STORAGE_REL_PATH_SOURCE_DIR".to_owned());
    }
    Ok(segs.join("/"))
}

pub fn load_custom_artifact_rules(data_root: &Path, project_id: &str) -> Vec<CustomArtifactRule> {
    let Ok(dir) = safe_project_dir(data_root, project_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(dir.join(RULES_FILE)) else {
        return Vec::new();
    };
    serde_json::from_str::<RuleStore>(&raw)
        .map(|s| s.rules)
        .unwrap_or_default()
}

pub fn upsert_custom_artifact_rule(
    data_root: &Path,
    project_id: &str,
    input: CustomArtifactRuleInput,
) -> Result<CustomArtifactRule, String> {
    let rel_path = normalize_custom_artifact_rel_path(&input.rel_path)?;
    let label = input.label.trim().to_owned();
    if label.is_empty() {
        return Err("STORAGE_RULE_LABEL_EMPTY".to_owned());
    }
    let id_seed = input.id.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&rel_path);
    let id = sanitize_slug(id_seed, "art");
    let rule = CustomArtifactRule {
        id: id.clone(),
        project_id: project_id.to_owned(),
        rel_path,
        category: input.category.unwrap_or(ArtifactCategory::Cache),
        label,
        description: input.description.unwrap_or_default().trim().to_owned(),
        registered_by: input
            .registered_by
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("agent")
            .to_owned(),
        enabled: input.enabled.unwrap_or(true),
        updated_at: now_iso(),
    };
    with_storage_ext_lock(data_root, project_id, || {
        let path = safe_project_dir(data_root, project_id)?.join(RULES_FILE);
        let mut rules = load_custom_artifact_rules(data_root, project_id);
        if let Some(slot) = rules.iter_mut().find(|r| r.id == id || r.rel_path.eq_ignore_ascii_case(&rule.rel_path)) {
            *slot = rule.clone();
        } else {
            if rules.len() >= MAX_RULES_PER_PROJECT {
                return Err("STORAGE_RULE_LIMIT_REACHED".to_owned());
            }
            rules.push(rule.clone());
        }
        atomic_write_json(&path, &RuleStore { rules })?;
        Ok(rule)
    })
}

pub fn delete_custom_artifact_rule(
    data_root: &Path,
    project_id: &str,
    rule_id: &str,
) -> Result<bool, String> {
    with_storage_ext_lock(data_root, project_id, || {
        let path = safe_project_dir(data_root, project_id)?.join(RULES_FILE);
        let mut rules = load_custom_artifact_rules(data_root, project_id);
        let before = rules.len();
        rules.retain(|r| r.id != rule_id);
        let removed = rules.len() != before;
        if removed {
            atomic_write_json(&path, &RuleStore { rules })?;
        }
        Ok(removed)
    })
}

pub fn load_agent_storage_findings(data_root: &Path, project_id: &str) -> Vec<AgentStorageFinding> {
    let Ok(dir) = safe_project_dir(data_root, project_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(dir.join(FINDINGS_FILE)) else {
        return Vec::new();
    };
    serde_json::from_str::<FindingStore>(&raw)
        .map(|s| s.findings)
        .unwrap_or_default()
}

pub fn upsert_agent_storage_finding(
    data_root: &Path,
    project_id: &str,
    input: AgentStorageFindingInput,
) -> Result<AgentStorageFinding, String> {
    let rel_path = normalize_custom_artifact_rel_path(&input.rel_path)?;
    let title = input.title.trim().to_owned();
    if title.is_empty() {
        return Err("STORAGE_FINDING_TITLE_EMPTY".to_owned());
    }
    let reason = input.reason.trim().to_owned();
    if reason.is_empty() {
        return Err("STORAGE_FINDING_REASON_EMPTY".to_owned());
    }
    let id_seed = input.id.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or(&rel_path);
    let id = sanitize_slug(id_seed, "find");
    let finding = AgentStorageFinding {
        id: id.clone(),
        project_id: project_id.to_owned(),
        worktree_id: input.worktree_id.filter(|s| !s.trim().is_empty()),
        rel_path,
        category: input.category.unwrap_or(ArtifactCategory::Cache),
        title,
        reason,
        risk_level: input
            .risk_level
            .as_deref()
            .map(str::trim)
            .filter(|s| matches!(*s, "safe" | "caution" | "review"))
            .unwrap_or("safe")
            .to_owned(),
        clean_command_preview: input.clean_command_preview.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
        source_agent: input
            .source_agent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("agent")
            .to_owned(),
        resolved: false,
        reported_at: now_iso(),
    };
    with_storage_ext_lock(data_root, project_id, || {
        let path = safe_project_dir(data_root, project_id)?.join(FINDINGS_FILE);
        let mut findings = load_agent_storage_findings(data_root, project_id);
        if let Some(slot) = findings.iter_mut().find(|f| f.id == id || f.rel_path.eq_ignore_ascii_case(&finding.rel_path)) {
            *slot = finding.clone();
        } else {
            findings.insert(0, finding.clone());
            findings.truncate(MAX_FINDINGS_PER_PROJECT);
        }
        atomic_write_json(&path, &FindingStore { findings })?;
        Ok(finding)
    })
}

pub fn resolve_agent_storage_finding(
    data_root: &Path,
    project_id: &str,
    finding_id: &str,
    resolved: bool,
) -> Result<Option<AgentStorageFinding>, String> {
    with_storage_ext_lock(data_root, project_id, || {
        let path = safe_project_dir(data_root, project_id)?.join(FINDINGS_FILE);
        let mut findings = load_agent_storage_findings(data_root, project_id);
        let mut updated = None;
        for f in &mut findings {
            if f.id == finding_id {
                f.resolved = resolved;
                updated = Some(f.clone());
                break;
            }
        }
        if updated.is_some() {
            atomic_write_json(&path, &FindingStore { findings })?;
        }
        Ok(updated)
    })
}

/// Runs deterministic built-in storage scan, then natively fuses enabled `CustomArtifactRule`s
/// and unresolved `AgentStorageFinding`s after live disk verification & deduplication.
pub fn inspect_projects_storage_with_extensions(
    data_root: &Path,
    projects: &[StorageProjectInput],
    scope: &str,
    shared_caches: Vec<SharedCacheInfo>,
) -> StorageScanResult {
    let mut result = inspect_projects_storage_with_caches(projects, scope, shared_caches);
    let wt_meta: HashMap<(String, String), (PathBuf, bool)> = projects
        .iter()
        .flat_map(|p| {
            p.worktrees
                .iter()
                .map(move |w| ((p.project_id.clone(), w.id.clone()), (w.path.clone(), p.is_git)))
        })
        .collect();

    let mut mutated = false;
    for group in &mut result.groups {
        let Some((wt_root, is_git)) = wt_meta.get(&(group.project_id.clone(), group.worktree_id.clone())) else {
            continue;
        };
        let rules = load_custom_artifact_rules(data_root, &group.project_id);
        let findings = load_agent_storage_findings(data_root, &group.project_id);
        if rules.is_empty() && findings.is_empty() {
            continue;
        }

        let mut existing_paths: HashSet<String> = group
            .artifacts
            .iter()
            .map(|a| a.rel_path.to_ascii_lowercase())
            .collect();

        for finding in findings.into_iter().filter(|f| {
            !f.resolved
                && (f.worktree_id.is_none() || f.worktree_id.as_deref() == Some(group.worktree_id.as_str()))
        }) {
            let key = finding.rel_path.to_ascii_lowercase();
            if let Some(existing) = group.artifacts.iter_mut().find(|a| a.rel_path.eq_ignore_ascii_case(&finding.rel_path)) {
                existing.source_agent = Some(finding.source_agent.clone());
                existing.reason = Some(finding.reason.clone());
                existing.finding_id = Some(finding.id.clone());
                mutated = true;
                continue;
            }
            let Some((target, size_bytes, file_count, last_modified_ms, idle_days, in_use, in_use_reason, truncated)) =
                measure_custom_dir_for_extension(wt_root, &finding.rel_path, *is_git)
            else {
                continue;
            };
            if truncated {
                result.truncated = true;
            }
            let name = target
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&finding.title)
                .to_owned();
            group.artifacts.push(ArtifactEntry {
                id: artifact_id_for_extension(&group.project_id, &group.worktree_id, &finding.rel_path),
                project_id: group.project_id.clone(),
                worktree_id: group.worktree_id.clone(),
                rel_path: finding.rel_path.clone(),
                full_path: display_path(&target),
                name,
                category: finding.category,
                ecosystem: "Agent 扩展",
                size_bytes,
                file_count,
                last_modified_ms,
                idle_days,
                in_use,
                in_use_reason,
                truncated,
                origin: "agent_finding".to_owned(),
                source_agent: Some(finding.source_agent),
                reason: Some(finding.reason),
                finding_id: Some(finding.id),
            });
            existing_paths.insert(key);
            mutated = true;
        }

        for rule in rules.into_iter().filter(|r| r.enabled) {
            let key = rule.rel_path.to_ascii_lowercase();
            if existing_paths.contains(&key) {
                continue;
            }
            let Some((target, size_bytes, file_count, last_modified_ms, idle_days, in_use, in_use_reason, truncated)) =
                measure_custom_dir_for_extension(wt_root, &rule.rel_path, *is_git)
            else {
                continue;
            };
            if truncated {
                result.truncated = true;
            }
            group.artifacts.push(ArtifactEntry {
                id: artifact_id_for_extension(&group.project_id, &group.worktree_id, &rule.rel_path),
                project_id: group.project_id.clone(),
                worktree_id: group.worktree_id.clone(),
                rel_path: rule.rel_path.clone(),
                full_path: display_path(&target),
                name: rule.label,
                category: rule.category,
                ecosystem: "自定义规则",
                size_bytes,
                file_count,
                last_modified_ms,
                idle_days,
                in_use,
                in_use_reason,
                truncated,
                origin: "custom_rule".to_owned(),
                source_agent: Some(rule.registered_by),
                reason: if rule.description.is_empty() { None } else { Some(rule.description) },
                finding_id: None,
            });
            existing_paths.insert(key);
            mutated = true;
        }
    }

    if mutated {
        recompute_storage_totals(&mut result);
    }
    result
}

pub fn clean_artifact_target_with_extensions(
    data_root: &Path,
    project_id: &str,
    worktree_id: &str,
    worktree_root: &Path,
    rel_path: &str,
    is_git: bool,
) -> CleanArtifactItemResult {
    clean_artifact_target_with_extensions_checked(
        data_root,
        project_id,
        worktree_id,
        worktree_root,
        rel_path,
        is_git,
        true,
    )
}

pub fn clean_artifact_target_with_extensions_checked(
    data_root: &Path,
    project_id: &str,
    worktree_id: &str,
    worktree_root: &Path,
    rel_path: &str,
    is_git: bool,
    allow_custom_extensions: bool,
) -> CleanArtifactItemResult {
    let builtin_res = clean_artifact_target(project_id, worktree_id, worktree_root, rel_path, is_git);
    let trimmed = rel_path.trim();
    if reject_absolute_or_leading_sep(trimmed) {
        return builtin_res;
    }
    let clean_norm = trimmed.replace('\\', "/").trim_end_matches('/').to_owned();

    let final_res = if builtin_res.status == CleanItemStatus::SkippedUnsafe {
        let rules = load_custom_artifact_rules(data_root, project_id);
        let findings = load_agent_storage_findings(data_root, project_id);
        let allowed_custom = rules
            .iter()
            .any(|r| r.enabled && r.rel_path.eq_ignore_ascii_case(&clean_norm))
            || findings.iter().any(|f| {
                !f.resolved
                    && (f.worktree_id.is_none() || f.worktree_id.as_deref() == Some(worktree_id))
                    && f.rel_path.eq_ignore_ascii_case(&clean_norm)
            });
        if allowed_custom {
            if !allow_custom_extensions {
                CleanArtifactItemResult {
                    project_id: project_id.to_owned(),
                    worktree_id: worktree_id.to_owned(),
                    rel_path: clean_norm.clone(),
                    status: CleanItemStatus::SkippedUnsafe,
                    freed_bytes: 0,
                    message: Some(
                        "自定义规则或 Agent 上报目录仅允许在 Helm 桌面端两步人工确认后清理"
                            .to_owned(),
                    ),
                }
            } else {
                clean_validated_custom_dir(project_id, worktree_id, worktree_root, &clean_norm, is_git)
            }
        } else {
            builtin_res
        }
    } else {
        builtin_res
    };

    if final_res.status == CleanItemStatus::Deleted {
        let findings = load_agent_storage_findings(data_root, project_id);
        for f in findings {
            if !f.resolved
                && (f.worktree_id.is_none() || f.worktree_id.as_deref() == Some(worktree_id))
                && f.rel_path.eq_ignore_ascii_case(&clean_norm)
            {
                let _ = resolve_agent_storage_finding(data_root, project_id, &f.id, true);
            }
        }
    }

    final_res
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::StorageWorktreeInput;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helm-storage-ext-{tag}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn custom_artifact_rules_reject_source_absolute_unc_and_vcs_dirs() {
        assert!(normalize_custom_artifact_rel_path("src/cache").is_err());
        assert!(normalize_custom_artifact_rel_path("ui").is_err());
        assert!(normalize_custom_artifact_rel_path("ui/src").is_err());
        assert!(normalize_custom_artifact_rel_path("assets/img").is_err());
        assert!(normalize_custom_artifact_rel_path("/tmp/cache").is_err());
        assert!(normalize_custom_artifact_rel_path(r"\\server\share\cache").is_err());
        assert!(normalize_custom_artifact_rel_path(r"C:\Temp\cache").is_err());
        assert!(normalize_custom_artifact_rel_path(".git/objects").is_err());
        assert!(normalize_custom_artifact_rel_path("../outside").is_err());
        assert_eq!(
            normalize_custom_artifact_rel_path(".playwright-cache/videos").unwrap(),
            ".playwright-cache/videos"
        );
    }

    #[test]
    fn mcp_cleanup_blocks_unapproved_agent_custom_dirs_and_concurrent_writes_stay_intact() {
        let root = tmp_dir("mcp-guard");
        let data = std::sync::Arc::new(root.join("data"));
        let repo = root.join("repo");
        let target = repo.join(".agent-custom-cache");
        fs::create_dir_all(&*data).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("a.bin"), vec![b'z'; 1024]).unwrap();

        upsert_agent_storage_finding(
            &data,
            "proj-mcp",
            AgentStorageFindingInput {
                id: Some("f1".to_owned()),
                worktree_id: Some("wt-1".to_owned()),
                rel_path: ".agent-custom-cache".to_owned(),
                category: Some(ArtifactCategory::Cache),
                title: "Custom".to_owned(),
                reason: "Temp".to_owned(),
                risk_level: Some("safe".to_owned()),
                clean_command_preview: None,
                source_agent: Some("codex".to_owned()),
            },
        )
        .unwrap();

        // MCP path (allow_custom_extensions = false) must NOT delete unapproved agent dir!
        let blocked = clean_artifact_target_with_extensions_checked(
            &data,
            "proj-mcp",
            "wt-1",
            &repo,
            ".agent-custom-cache",
            false,
            false,
        );
        assert_eq!(blocked.status, CleanItemStatus::SkippedUnsafe);
        assert!(target.exists(), "directory must remain untouched when allow_custom_extensions=false");

        // Wrong worktree_id must also refuse even when allow_custom_extensions=true
        let wrong_wt = clean_artifact_target_with_extensions_checked(
            &data,
            "proj-mcp",
            "wt-other",
            &repo,
            ".agent-custom-cache",
            false,
            true,
        );
        assert_eq!(wrong_wt.status, CleanItemStatus::SkippedUnsafe);
        assert!(target.exists());

        // Concurrent rule upserts must preserve every single rule under cross-process file lock
        let mut handles = Vec::new();
        for i in 0..8 {
            let d = std::sync::Arc::clone(&data);
            handles.push(std::thread::spawn(move || {
                upsert_custom_artifact_rule(
                    &d,
                    "proj-mcp",
                    CustomArtifactRuleInput {
                        id: Some(format!("r-{i}")),
                        rel_path: format!(".custom-cache-{i}"),
                        category: Some(ArtifactCategory::Cache),
                        label: format!("Cache {i}"),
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
        assert_eq!(load_custom_artifact_rules(&data, "proj-mcp").len(), 8);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn agent_storage_finding_merges_live_size_and_cleans_safely() {
        let root = tmp_dir("fuse");
        let data = root.join("data");
        let repo = root.join("repo");
        let cache_dir = repo.join(".playwright-cache");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&cache_dir).unwrap();
        fs::write(cache_dir.join("trace.zip"), vec![b'x'; 2048]).unwrap();

        upsert_agent_storage_finding(
            &data,
            "proj-1",
            AgentStorageFindingInput {
                id: Some("pw-cache".to_owned()),
                worktree_id: Some("wt-1".to_owned()),
                rel_path: ".playwright-cache".to_owned(),
                category: Some(ArtifactCategory::Cache),
                title: "Playwright 录制缓存".to_owned(),
                reason: "历史测试录像可安全清理".to_owned(),
                risk_level: Some("safe".to_owned()),
                clean_command_preview: None,
                source_agent: Some("claude".to_owned()),
            },
        )
        .unwrap();

        let projects = vec![StorageProjectInput {
            project_id: "proj-1".to_owned(),
            project_name: "demo".to_owned(),
            is_git: false,
            worktrees: vec![StorageWorktreeInput {
                id: "wt-1".to_owned(),
                name: "main".to_owned(),
                path: repo.clone(),
                branch: Some("main".to_owned()),
                is_main: true,
            }],
        }];

        let scan = inspect_projects_storage_with_extensions(&data, &projects, "project", Vec::new());
        assert_eq!(scan.total_bytes, 2048);
        assert_eq!(scan.groups[0].artifacts.len(), 1);
        assert_eq!(scan.groups[0].artifacts[0].origin, "agent_finding");
        assert_eq!(scan.groups[0].artifacts[0].source_agent.as_deref(), Some("claude"));

        let cleaned = clean_artifact_target_with_extensions(&data, "proj-1", "wt-1", &repo, ".playwright-cache", false);
        assert_eq!(cleaned.status, CleanItemStatus::Deleted);
        assert_eq!(cleaned.freed_bytes, 2048);
        assert!(!cache_dir.exists());

        let findings_after = load_agent_storage_findings(&data, "proj-1");
        assert!(findings_after[0].resolved, "cleaning finding dir must auto-resolve finding");

        let _ = fs::remove_dir_all(&root);
    }
}
