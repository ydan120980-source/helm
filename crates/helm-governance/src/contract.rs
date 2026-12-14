//! Frozen task contracts (SHA-256 canonical digest), append-bounded Evidence Ledger
//! persisted in Helm's app data directory (zero pollution to target git repos),
//! and `REVIEW.md` template scaffolding.

use crate::models::{
    now_iso, AcceptanceCriterion, EvidenceLedgerEntry, InitReviewResult, TaskContract,
    TaskContractInput,
};
use crate::policy::sanitize_pattern_list;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_LEDGER_PER_WORKTREE: usize = 20;
const MAX_LEDGER_TOTAL: usize = 80;
static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

fn sanitize_id(raw: &str) -> Option<String> {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

pub(crate) fn safe_project_dir(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    let clean = sanitize_id(project_id).ok_or_else(|| "PROJECT_NOT_FOUND".to_owned())?;
    Ok(data_root.join("governance").join(clean))
}

fn contract_path(data_root: &Path, project_id: &str, worktree_id: &str) -> Result<PathBuf, String> {
    let dir = safe_project_dir(data_root, project_id)?;
    let wt = sanitize_id(worktree_id).unwrap_or_else(|| "default".to_owned());
    Ok(dir.join("contracts").join(format!("{wt}.json")))
}

pub(crate) fn atomic_write_json<T: serde::Serialize>(target: &Path, value: &T) -> Result<(), String> {
    let Some(parent) = target.parent() else {
        return Err("GOVERNANCE_WRITE_FAILED".to_owned());
    };
    fs::create_dir_all(parent).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    let body = serde_json::to_string_pretty(value).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        "{}.{}.{}.tmp",
        target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("state"),
        std::process::id(),
        seq
    ));
    fs::write(&tmp, format!("{body}\n")).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    let mut renamed = false;
    for attempt in 0..6u32 {
        match fs::rename(&tmp, target) {
            Ok(()) => {
                renamed = true;
                break;
            }
            Err(err) if cfg!(windows) && matches!(err.raw_os_error(), Some(5 | 32 | 33)) && attempt < 5 => {
                std::thread::sleep(std::time::Duration::from_millis(20u64 << attempt.min(3)));
            }
            Err(_) => break,
        }
    }
    if !renamed {
        let _ = fs::remove_file(&tmp);
        return Err("GOVERNANCE_WRITE_FAILED".to_owned());
    }
    Ok(())
}

/// Computes canonical SHA-256 over the immutable scope fields of a contract:
/// schema_version, task_id, title, goal, base_sha, allowed_paths, forbidden_paths,
/// and acceptance criterion texts (excluding mutable `checked` / `stage` / `updated_at`).
pub fn compute_contract_digest(contract: &TaskContract) -> String {
    let mut allowed = contract.allowed_paths.clone();
    allowed.sort();
    let mut forbidden = contract.forbidden_paths.clone();
    forbidden.sort();
    let acceptance_texts: Vec<&str> = contract
        .acceptance
        .iter()
        .map(|a| a.text.trim())
        .collect();

    let canonical = json!({
        "acceptance": acceptance_texts,
        "allowed_paths": allowed,
        "base_sha": contract.base_sha,
        "forbidden_paths": forbidden,
        "goal": contract.goal.trim(),
        "schema_version": contract.schema_version,
        "task_id": contract.task_id,
        "title": contract.title.trim(),
    });
    let serialized = serde_json::to_string(&canonical).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(serialized.as_bytes());
    format!("{:x}", hasher.finalize())
}

pub fn build_contract(
    input: TaskContractInput,
    existing: Option<&TaskContract>,
    current_head_sha: Option<String>,
) -> Result<TaskContract, String> {
    let title = input.title.trim().to_owned();
    let goal = input.goal.trim().to_owned();
    if title.is_empty() || goal.is_empty() {
        return Err("GOVERNANCE_CONTRACT_INVALID".to_owned());
    }
    let now = now_iso();
    let task_id = input
        .task_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| existing.map(|e| e.task_id.clone()))
        .unwrap_or_else(|| {
            let mut h = Sha256::new();
            h.update(title.as_bytes());
            h.update(now.as_bytes());
            format!("task-{}", &format!("{:x}", h.finalize())[..8])
        });

    let base_sha = input
        .base_sha
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| existing.and_then(|e| e.base_sha.clone()))
        .or(current_head_sha);

    let allowed_paths = sanitize_pattern_list(&input.allowed_paths);
    let forbidden_paths = sanitize_pattern_list(&input.forbidden_paths);

    let mut acceptance = Vec::new();
    for (idx, item) in input.acceptance.into_iter().take(30).enumerate() {
        let text = item.text.trim().to_owned();
        if text.is_empty() {
            continue;
        }
        let id = if item.id.trim().is_empty() {
            format!("ac-{}", idx + 1)
        } else {
            item.id.trim().to_owned()
        };
        acceptance.push(AcceptanceCriterion {
            id,
            text,
            checked: item.checked,
        });
    }

    let mut contract = TaskContract {
        schema_version: "helm.contract/v1".to_owned(),
        task_id,
        title,
        goal,
        stage: input.stage,
        base_sha,
        allowed_paths,
        forbidden_paths,
        acceptance,
        contract_digest: String::new(),
        created_at: existing.map_or_else(|| now.clone(), |e| e.created_at.clone()),
        updated_at: now,
    };
    contract.contract_digest = compute_contract_digest(&contract);
    Ok(contract)
}

pub fn load_contract(data_root: &Path, project_id: &str, worktree_id: &str) -> Option<TaskContract> {
    let path = contract_path(data_root, project_id, worktree_id).ok()?;
    let raw = fs::read_to_string(path).ok()?;
    let contract = serde_json::from_str::<TaskContract>(&raw).ok()?;
    // Security (P1-4): Reject contracts whose persisted digest was tampered with on disk.
    if contract.contract_digest.is_empty()
        || contract.contract_digest != compute_contract_digest(&contract)
    {
        return None;
    }
    Some(contract)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceTrustRecord {
    version: u32,
    trusted_roots: Vec<String>,
    updated_at: String,
}

fn trust_file_path(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    Ok(safe_project_dir(data_root, project_id)?.join("trust.json"))
}

pub fn is_workspace_trusted(data_root: &Path, project_id: &str, worktree: &Path) -> bool {
    let Ok(path) = trust_file_path(data_root, project_id) else {
        return false;
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return false;
    };
    let Ok(rec) = serde_json::from_str::<WorkspaceTrustRecord>(&raw) else {
        return false;
    };
    let norm = project_workspace::normalize_path(worktree);
    rec.trusted_roots.iter().any(|r| r == &norm)
}

pub fn set_workspace_trusted(
    data_root: &Path,
    project_id: &str,
    worktree: &Path,
    trusted: bool,
) -> Result<bool, String> {
    let dir = safe_project_dir(data_root, project_id)?;
    fs::create_dir_all(&dir).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    let path = dir.join("trust.json");
    let mut rec = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<WorkspaceTrustRecord>(&raw).ok())
        .unwrap_or(WorkspaceTrustRecord {
            version: 1,
            trusted_roots: Vec::new(),
            updated_at: now_iso(),
        });
    let norm = project_workspace::normalize_path(worktree);
    rec.trusted_roots.retain(|r| r != &norm);
    if trusted {
        rec.trusted_roots.push(norm);
    }
    rec.updated_at = now_iso();
    atomic_write_json(&path, &rec)?;
    Ok(trusted)
}

/// Loads all persisted task contracts across every worktree for `project_id`.
/// Returns sorted `(worktree_id, TaskContract)` pairs.
pub fn load_all_project_contracts(data_root: &Path, project_id: &str) -> Vec<(String, TaskContract)> {
    let Ok(dir) = safe_project_dir(data_root, project_id) else {
        return Vec::new();
    };
    let contracts_dir = dir.join("contracts");
    let Ok(entries) = fs::read_dir(&contracts_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if let Ok(contract) = serde_json::from_str::<TaskContract>(&raw) {
            if !contract.contract_digest.is_empty()
                && contract.contract_digest == compute_contract_digest(&contract)
            {
                out.push((stem.to_owned(), contract));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

pub fn save_contract(
    data_root: &Path,
    project_id: &str,
    worktree_id: &str,
    contract: &TaskContract,
) -> Result<(), String> {
    let path = contract_path(data_root, project_id, worktree_id)?;
    atomic_write_json(&path, contract)
}

pub fn clear_contract(data_root: &Path, project_id: &str, worktree_id: &str) -> Result<(), String> {
    let path = contract_path(data_root, project_id, worktree_id)?;
    if path.exists() {
        fs::remove_file(path).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    }
    Ok(())
}

pub fn load_ledger(data_root: &Path, project_id: &str) -> Vec<EvidenceLedgerEntry> {
    let Ok(dir) = safe_project_dir(data_root, project_id) else {
        return Vec::new();
    };
    let path = dir.join("ledger.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<EvidenceLedgerEntry>>(&raw).unwrap_or_default()
}

pub fn append_ledger(
    data_root: &Path,
    project_id: &str,
    entry: EvidenceLedgerEntry,
) -> Result<Vec<EvidenceLedgerEntry>, String> {
    let dir = safe_project_dir(data_root, project_id)?;
    let mut entries = load_ledger(data_root, project_id);
    entries.insert(0, entry);
    // Bound per worktree (20) and overall (80) so one busy worktree never evicts another's evidence.
    let mut per_wt: HashMap<String, usize> = HashMap::new();
    entries.retain(|item| {
        let count = per_wt.entry(item.worktree_id.clone()).or_insert(0);
        if *count >= MAX_LEDGER_PER_WORKTREE {
            false
        } else {
            *count += 1;
            true
        }
    });
    entries.truncate(MAX_LEDGER_TOTAL);
    atomic_write_json(&dir.join("ledger.json"), &entries)?;
    Ok(entries)
}

pub fn init_review_md(repo_root: &Path, stacks: &[String], overwrite: bool) -> Result<InitReviewResult, String> {
    if !repo_root.is_dir() {
        return Err("PROJECT_NOT_FOUND".to_owned());
    }
    let target = repo_root.join("REVIEW.md");
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err("GOVERNANCE_PATH_REJECTED".to_owned());
        }
        if meta.is_file() && !overwrite {
            return Ok(InitReviewResult {
                path: "REVIEW.md".to_owned(),
                created: false,
                already_existed: true,
            });
        }
    }

    let mut stack_section = String::new();
    if stacks.iter().any(|s| s == "rust") {
        stack_section.push_str("- **Rust**: 避免模块循环依赖、热循环内未缓存正则、`unwrap()` 滥用与未清理的临时编译目录。\n");
    }
    if stacks.iter().any(|s| s == "ts_js") {
        stack_section.push_str("- **TypeScript / React**: 保持单向依赖与零循环导入、严格类型检查通过、不新增死导出或裸写样式债务。\n");
    }
    if stacks.iter().any(|s| s == "python") {
        stack_section.push_str("- **Python**: 确认依赖边界清晰、无未声明外部包、通过静态与单元测试。\n");
    }
    if stack_section.is_empty() {
        stack_section.push_str("- **模块边界**: 保持模块深、接口窄，拒绝循环依赖与跨层越权访问。\n");
    }

    let content = format!(
        "# Code Review Standards (`REVIEW.md`)\n\n\
         本文件定义本仓库的代码评审与合并验收标准（兼容 Claude Code、GitHub Copilot 与 Helm 治理控制面）。\n\n\
         ## 1. 阻断级检查（必须修复后才能合并）\n\
         - **安全与隐私**：严禁提交密钥、令牌、凭据文件、个人绝对路径或未授权外联代码。\n\
         - **审写分离**：除非任务明确授权，不得修改治理规则、白名单（`.deslop-please.allow`）、CI 工作流或削弱既有测试以绕过检查。\n\
         - **正确性与边界**：重点审查竞态条件、错误处理吞异常、状态漂移、破坏性接口变更及越界文件改动。\n\n\
         ## 2. 架构与技术栈守卫\n\
         {stack_section}\n\
         ## 3. 测试与证据要求\n\
         - 所有功能改动与缺陷修复须附带可复现的验证证据（精确提交 SHA 与原生退出码）。\n\
         - 缺失工具或跳过执行的检查须如实标为 `NOT_RUN`，不得视为通过。\n\
         - 禁止通过 `sleep` 硬等、删用例或弱断言敷衍测试。\n"
    );

    fs::write(&target, content).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    Ok(InitReviewResult {
        path: "REVIEW.md".to_owned(),
        created: true,
        already_existed: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_digest_stays_stable_when_toggling_acceptance_checkbox_but_changes_on_scope_edit() {
        let input = TaskContractInput {
            task_id: Some("task-demo".to_owned()),
            title: "Add governance".to_owned(),
            goal: "Implement v1".to_owned(),
            stage: crate::models::ContractStage::Implement,
            base_sha: Some("abcdef123456".to_owned()),
            allowed_paths: vec!["crates/helm-governance/**".to_owned()],
            forbidden_paths: vec!["src/**".to_owned()],
            acceptance: vec![AcceptanceCriterion {
                id: "ac-1".to_owned(),
                text: "All unit tests pass".to_owned(),
                checked: false,
            }],
        };
        let c1 = build_contract(input.clone(), None, None).unwrap();
        let mut toggled = input.clone();
        toggled.acceptance[0].checked = true;
        toggled.stage = crate::models::ContractStage::Verify;
        let c2 = build_contract(toggled, Some(&c1), None).unwrap();
        assert_eq!(c1.contract_digest, c2.contract_digest);

        let mut widened = input;
        widened.allowed_paths.push("src/**".to_owned());
        let c3 = build_contract(widened, Some(&c1), None).unwrap();
        assert_ne!(c1.contract_digest, c3.contract_digest);
    }

    #[test]
    fn init_review_md_does_not_overwrite_existing_by_default() {
        let tmp = tempfile::tempdir().unwrap();
        let r1 = init_review_md(tmp.path(), &["rust".to_owned()], false).unwrap();
        assert!(r1.created && !r1.already_existed);
        fs::write(tmp.path().join("REVIEW.md"), "custom review").unwrap();
        let r2 = init_review_md(tmp.path(), &["rust".to_owned()], false).unwrap();
        assert!(!r2.created && r2.already_existed);
        assert_eq!(fs::read_to_string(tmp.path().join("REVIEW.md")).unwrap(), "custom review");
    }
}
