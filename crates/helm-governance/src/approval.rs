//! Per-file content-hash approval records, worktree-private Git hook mirror,
//! safe tracked-file revert, and per-project ignored external tools.
//!
//! Authoritative state lives in Helm's app data directory (`<data_root>/governance/<project_id>/`)
//! with zero pollution to the target repository's working tree or `.helm/policy.json`.

use crate::contract::{atomic_write_json, safe_project_dir};
use crate::models::{
    now_iso, ApprovedViolation, FileApproval, FileRevertResult, ProtectedPathsPolicy,
    ProtectedViolation, StaleApprovalNotice, TaskContract, ViolationReason,
};
use crate::policy::{evaluate_violations, normalize_repo_rel_path};
use crate::runner::{find_executable, run_command, safe_git_args, RunSpec};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const APPROVALS_FILE: &str = "approvals.json";
const IGNORED_TOOLS_FILE: &str = "ignored-tools.json";
pub const GIT_APPROVAL_MIRROR_FILE: &str = "helm-approved-hashes.tsv";
const MAX_APPROVALS_PER_PROJECT: usize = 200;

#[derive(Debug, Clone)]
pub struct FileFingerprint {
    pub content_sha256: String,
    pub git_blob_oid: Option<String>,
    pub modified_at: Option<String>,
    pub exists: bool,
}

fn approvals_path(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    Ok(safe_project_dir(data_root, project_id)?.join(APPROVALS_FILE))
}

fn ignored_tools_path(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    Ok(safe_project_dir(data_root, project_id)?.join(IGNORED_TOOLS_FILE))
}

/// Validates that `rel_path` stays strictly inside `worktree` with no symlink escape.
fn validate_safe_worktree_path(worktree: &Path, rel_path: &str) -> Result<(String, PathBuf), String> {
    let norm = normalize_repo_rel_path(rel_path).ok_or_else(|| "GOVERNANCE_PATH_REJECTED".to_owned())?;
    let mut cur = worktree.to_path_buf();
    for seg in norm.split('/') {
        cur.push(seg);
        if let Ok(meta) = fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() {
                return Err("GOVERNANCE_PATH_REJECTED".to_owned());
            }
        }
    }
    Ok((norm, cur))
}

fn compute_git_blob_oid(worktree: &Path, rel_path: &str) -> Option<String> {
    let git_exe = find_executable(&["git.exe", "git"], &[])?;
    let mut spec = RunSpec::new(
        git_exe,
        safe_git_args(&["-c", "core.quotepath=false", "hash-object", "--", rel_path]),
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(5);
    spec.max_output_bytes = 256;
    let out = run_command(&spec, &|| false).ok()?;
    if !out.success() {
        return None;
    }
    let oid = out.stdout.trim();
    if oid.len() >= 40 && oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(oid.to_ascii_lowercase())
    } else {
        None
    }
}

/// Computes content SHA-256, Git blob OID, and file mtime for a repository-relative path.
/// Deleted files receive sentinel hash `"DELETED"`.
pub fn compute_file_fingerprint(worktree: &Path, rel_path: &str) -> Result<FileFingerprint, String> {
    let (norm, full) = validate_safe_worktree_path(worktree, rel_path)?;
    match fs::symlink_metadata(&full) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(FileFingerprint {
            content_sha256: "DELETED".to_owned(),
            git_blob_oid: Some("DELETED".to_owned()),
            modified_at: None,
            exists: false,
        }),
        Err(_) => Err("GOVERNANCE_FILE_UNREADABLE".to_owned()),
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err("GOVERNANCE_PATH_REJECTED".to_owned());
            }
            let mut file = fs::File::open(&full).map_err(|_| "GOVERNANCE_FILE_UNREADABLE".to_owned())?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 32 * 1024];
            loop {
                let n = file.read(&mut buf).map_err(|_| "GOVERNANCE_FILE_UNREADABLE".to_owned())?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            let content_sha256 = format!("{:x}", hasher.finalize());
            let modified_at = meta.modified().ok().map(|m| {
                let dt: chrono::DateTime<chrono::Utc> = m.into();
                dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            });
            let git_blob_oid = compute_git_blob_oid(worktree, &norm);
            Ok(FileFingerprint {
                content_sha256,
                git_blob_oid,
                modified_at,
                exists: true,
            })
        }
    }
}

pub fn load_approvals(data_root: &Path, project_id: &str) -> Vec<FileApproval> {
    let Ok(path) = approvals_path(data_root, project_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<FileApproval>>(&raw).unwrap_or_default()
}

fn save_approvals(data_root: &Path, project_id: &str, items: &[FileApproval]) -> Result<(), String> {
    let path = approvals_path(data_root, project_id)?;
    atomic_write_json(&path, &items)
}

fn resolve_worktree_git_dir(worktree: &Path) -> Option<PathBuf> {
    let git_exe = find_executable(&["git.exe", "git"], &[])?;
    let mut spec = RunSpec::new(
        git_exe,
        safe_git_args(&["rev-parse", "--git-dir"]),
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(4);
    spec.max_output_bytes = 2048;
    let out = run_command(&spec, &|| false).ok()?;
    if !out.success() {
        return None;
    }
    let raw = out.stdout.trim();
    if raw.is_empty() {
        return None;
    }
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        Some(p)
    } else {
        Some(worktree.join(p))
    }
}

/// Atomically mirrors currently valid hash approvals for `worktree_id` into `<git-dir>/helm-approved-hashes.tsv`.
/// Because `<git-dir>` is private Git metadata, this produces zero `git status` noise and stays isolated per worktree.
pub fn sync_git_approval_mirror(worktree: &Path, worktree_id: &str, approvals: &[FileApproval]) {
    let Some(git_dir) = resolve_worktree_git_dir(worktree) else {
        return;
    };
    if !git_dir.is_dir() {
        return;
    }
    let target = git_dir.join(GIT_APPROVAL_MIRROR_FILE);
    let mut lines = BTreeSet::new();
    for item in approvals {
        if item.worktree_id != worktree_id {
            continue;
        }
        let Some(ref oid) = item.git_blob_oid else {
            continue;
        };
        if oid.is_empty() || oid.contains('\t') || oid.contains('\n') || oid.contains('\r') {
            continue;
        }
        let Ok(fp) = compute_file_fingerprint(worktree, &item.path) else {
            continue;
        };
        if fp.content_sha256 != item.content_sha256 {
            continue;
        }
        let path_lower = item.path.replace('\\', "/").to_lowercase();
        lines.insert(format!("{oid}\t{path_lower}"));
    }

    if lines.is_empty() {
        let _ = fs::remove_file(&target);
        return;
    }

    let mut content = String::from("# Helm worktree-private approved protected-file blob hashes (auto-managed)\n");
    for line in lines {
        content.push_str(&line);
        content.push('\n');
    }
    let tmp = git_dir.join(format!("{GIT_APPROVAL_MIRROR_FILE}.{}.tmp", std::process::id()));
    if fs::write(&tmp, content).is_ok() {
        if fs::rename(&tmp, &target).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn approve_violation(
    data_root: &Path,
    project_id: &str,
    worktree_id: &str,
    worktree: &Path,
    rel_path: &str,
    reason: ViolationReason,
    note: Option<&str>,
    head_sha: Option<String>,
) -> Result<FileApproval, String> {
    let (norm, _) = validate_safe_worktree_path(worktree, rel_path)?;
    let fp = compute_file_fingerprint(worktree, &norm)?;
    let approved_at = now_iso();
    let clean_note = note
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(240).collect::<String>())
        .unwrap_or_else(|| "人工复核 Diff 后放行".to_owned());

    let mut id_hasher = Sha256::new();
    id_hasher.update(worktree_id.as_bytes());
    id_hasher.update(b":");
    id_hasher.update(norm.to_ascii_lowercase().as_bytes());
    id_hasher.update(b":");
    id_hasher.update(fp.content_sha256.as_bytes());
    id_hasher.update(b":");
    id_hasher.update(approved_at.as_bytes());
    let id = format!("appr-{}", &format!("{:x}", id_hasher.finalize())[..12]);

    let record = FileApproval {
        id,
        worktree_id: worktree_id.to_owned(),
        path: norm.clone(),
        reason,
        content_sha256: fp.content_sha256,
        git_blob_oid: fp.git_blob_oid,
        note: clean_note,
        approved_at,
        head_sha,
    };

    let mut existing = load_approvals(data_root, project_id);
    existing.retain(|item| {
        !(item.worktree_id == worktree_id
            && item.path.eq_ignore_ascii_case(&norm)
            && item.reason == reason)
    });
    existing.insert(0, record.clone());
    existing.truncate(MAX_APPROVALS_PER_PROJECT);
    save_approvals(data_root, project_id, &existing)?;
    sync_git_approval_mirror(worktree, worktree_id, &existing);
    Ok(record)
}

pub fn revoke_approval(
    data_root: &Path,
    project_id: &str,
    worktree_id: &str,
    worktree: &Path,
    approval_id: &str,
) -> Result<bool, String> {
    let mut existing = load_approvals(data_root, project_id);
    let before = existing.len();
    existing.retain(|item| item.id != approval_id);
    let removed = existing.len() != before;
    if removed {
        save_approvals(data_root, project_id, &existing)?;
        sync_git_approval_mirror(worktree, worktree_id, &existing);
    }
    Ok(removed)
}

/// Safely reverts a single Git-tracked modified file back to `HEAD`.
/// Explicitly refuses untracked files so user-created files are never irreversibly deleted.
pub fn revert_tracked_file(worktree: &Path, rel_path: &str) -> Result<FileRevertResult, String> {
    let (norm, _) = validate_safe_worktree_path(worktree, rel_path)?;
    let git_exe = find_executable(&["git.exe", "git"], &[]).ok_or_else(|| "GIT_UNAVAILABLE".to_owned())?;

    let mut head_spec = RunSpec::new(
        git_exe.clone(),
        safe_git_args(&["rev-parse", "--verify", "HEAD"]),
        worktree.to_path_buf(),
    );
    head_spec.timeout = Duration::from_secs(5);
    let head_ok = run_command(&head_spec, &|| false).ok().is_some_and(|o| o.success());
    if !head_ok {
        return Err("GOVERNANCE_REVERT_NO_HEAD".to_owned());
    }

    let mut tracked_spec = RunSpec::new(
        git_exe.clone(),
        safe_git_args(&["-c", "core.quotepath=false", "ls-files", "--error-unmatch", "--", &norm]),
        worktree.to_path_buf(),
    );
    tracked_spec.timeout = Duration::from_secs(5);
    let tracked = run_command(&tracked_spec, &|| false).ok().is_some_and(|o| o.success());
    if !tracked {
        return Err("GOVERNANCE_REVERT_UNTRACKED".to_owned());
    }

    let mut reset_spec = RunSpec::new(
        git_exe.clone(),
        safe_git_args(&["-c", "core.quotepath=false", "reset", "HEAD", "--", &norm]),
        worktree.to_path_buf(),
    );
    reset_spec.timeout = Duration::from_secs(8);
    let _ = run_command(&reset_spec, &|| false);

    let mut checkout_spec = RunSpec::new(
        git_exe,
        safe_git_args(&["-c", "core.quotepath=false", "checkout", "HEAD", "--", &norm]),
        worktree.to_path_buf(),
    );
    checkout_spec.timeout = Duration::from_secs(8);
    let out = run_command(&checkout_spec, &|| false).map_err(|_| "GOVERNANCE_REVERT_FAILED".to_owned())?;
    if !out.success() {
        return Err("GOVERNANCE_REVERT_FAILED".to_owned());
    }
    Ok(FileRevertResult {
        path: norm.clone(),
        reverted: true,
        message: format!("已将 `{norm}` 还原到 HEAD 版本"),
    })
}

pub fn load_ignored_tools(data_root: &Path, project_id: &str) -> Vec<String> {
    let Ok(path) = ignored_tools_path(data_root, project_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut list = serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default();
    list.retain(|id| !is_non_ignorable_check(id));
    list.sort();
    list.dedup();
    list
}

fn is_non_ignorable_check(tool_id: &str) -> bool {
    matches!(tool_id, "protected-paths" | "builtin-cycle-scan" | "resource-guard")
}

pub fn set_tool_ignored(
    data_root: &Path,
    project_id: &str,
    tool_id: &str,
    ignored: bool,
) -> Result<Vec<String>, String> {
    let clean = tool_id.trim();
    if clean.is_empty()
        || clean.len() > 64
        || !clean.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        || is_non_ignorable_check(clean)
    {
        return Err("GOVERNANCE_TOOL_INVALID".to_owned());
    }
    let mut set: BTreeSet<String> = load_ignored_tools(data_root, project_id).into_iter().collect();
    if ignored {
        set.insert(clean.to_owned());
    } else {
        set.remove(clean);
    }
    let list: Vec<String> = set.into_iter().collect();
    let path = ignored_tools_path(data_root, project_id)?;
    atomic_write_json(&path, &list)?;
    Ok(list)
}

#[derive(Debug, Clone, Default)]
pub struct ViolationEvaluation {
    pub active: Vec<ProtectedViolation>,
    pub approved: Vec<ApprovedViolation>,
    pub stale: Vec<StaleApprovalNotice>,
}

fn parse_numstat_into(raw: &str, out: &mut HashMap<String, (u32, u32)>) {
    for line in raw.lines() {
        let mut parts = line.splitn(3, '\t');
        let Some(a_str) = parts.next() else { continue };
        let Some(r_str) = parts.next() else { continue };
        let Some(path_raw) = parts.next() else { continue };
        let added = a_str.trim().parse::<u32>().unwrap_or(0);
        let removed = r_str.trim().parse::<u32>().unwrap_or(0);
        if let Some(norm) = normalize_repo_rel_path(path_raw) {
            let entry = out.entry(norm.to_ascii_lowercase()).or_insert((0, 0));
            entry.0 = entry.0.saturating_add(added);
            entry.1 = entry.1.saturating_add(removed);
        }
    }
}

fn collect_diff_numstats(worktree: &Path, base_sha: Option<&str>) -> HashMap<String, (u32, u32)> {
    let mut stats = HashMap::new();
    let Some(git_exe) = find_executable(&["git.exe", "git"], &[]) else {
        return stats;
    };
    let never = || false;
    let mut cmds: Vec<Vec<String>> = vec![
        safe_git_args(&["-c", "core.quotepath=false", "diff", "--numstat", "--no-renames", "--"]),
        safe_git_args(&["-c", "core.quotepath=false", "diff", "--cached", "--numstat", "--no-renames", "--"]),
    ];
    if let Some(base) = base_sha.filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())) {
        let range = format!("{base}..HEAD");
        cmds.push(safe_git_args(&[
            "-c",
            "core.quotepath=false",
            "diff",
            "--numstat",
            "--no-renames",
            &range,
            "--",
        ]));
    }
    for args in cmds {
        let mut spec = RunSpec::new(git_exe.clone(), args, worktree.to_path_buf());
        spec.timeout = Duration::from_secs(6);
        if let Ok(out) = run_command(&spec, &never) {
            if out.success() {
                parse_numstat_into(&out.stdout, &mut stats);
            }
        }
    }
    stats
}

/// Evaluates changed files against `policy` and `contract`, enriches each hit with
/// content SHA-256 / mtime / diff line counts, and filters out exact hash-matched approvals.
/// Any approval whose content hash no longer matches the current file is reported as `stale`
/// and the file immediately resumes blocking.
pub fn evaluate_violations_with_approvals(
    worktree: &Path,
    worktree_id: &str,
    changed_files: &[(String, String)],
    policy: &ProtectedPathsPolicy,
    contract: Option<&TaskContract>,
    approvals: &[FileApproval],
) -> ViolationEvaluation {
    let raw = evaluate_violations(changed_files, policy, contract);
    if raw.is_empty() {
        return ViolationEvaluation::default();
    }

    let base_sha = contract.and_then(|c| c.base_sha.as_deref());
    let numstats = collect_diff_numstats(worktree, base_sha);
    let mut fp_cache: HashMap<String, Option<FileFingerprint>> = HashMap::new();
    let mut result = ViolationEvaluation::default();

    for mut v in raw {
        let lower = v.path.to_ascii_lowercase();
        let fp = fp_cache
            .entry(lower.clone())
            .or_insert_with(|| compute_file_fingerprint(worktree, &v.path).ok())
            .clone();
        let (added, removed) = numstats
            .get(&lower)
            .copied()
            .map(|(a, r)| (Some(a), Some(r)))
            .unwrap_or((None, None));
        v.content_sha256 = fp.as_ref().map(|f| f.content_sha256.clone());
        v.modified_at = fp.as_ref().and_then(|f| f.modified_at.clone());
        v.added = added;
        v.removed = removed;

        let matched_approval = approvals.iter().find(|a| {
            a.worktree_id == worktree_id
                && a.path.eq_ignore_ascii_case(&v.path)
                && a.reason == v.reason
        });

        match (matched_approval, fp.as_ref()) {
            (Some(appr), Some(cur_fp)) if appr.content_sha256 == cur_fp.content_sha256 => {
                result.approved.push(ApprovedViolation {
                    path: v.path,
                    reason: v.reason,
                    source: v.source,
                    matched_rule: v.matched_rule,
                    modified_at: v.modified_at,
                    added: v.added,
                    removed: v.removed,
                    approval: appr.clone(),
                });
            }
            (Some(appr), cur_fp) => {
                result.stale.push(StaleApprovalNotice {
                    approval_id: appr.id.clone(),
                    path: v.path.clone(),
                    reason: v.reason,
                    approved_at: appr.approved_at.clone(),
                    approved_sha256: appr.content_sha256.clone(),
                    current_sha256: cur_fp.map(|f| f.content_sha256.clone()),
                    note: appr.note.clone(),
                });
                result.active.push(v);
            }
            (None, _) => {
                result.active.push(v);
            }
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git should run");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn hash_approval_mirrors_to_private_git_dir_and_invalidates_on_subsequent_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let app_data = tmp.path().join("app");
        fs::create_dir_all(&repo).unwrap();

        assert!(Command::new("git").args(["init", "-b", "main"]).arg(&repo).status().unwrap().success());
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        fs::write(repo.join("AGENTS.md"), "# v1\n").unwrap();
        git(&repo, &["add", "AGENTS.md"]);
        git(&repo, &["commit", "-m", "init"]);

        // Edit protected file
        fs::write(repo.join("AGENTS.md"), "# v2\n").unwrap();
        let appr = approve_violation(
            &app_data,
            "proj1",
            "wt-main",
            &repo,
            "AGENTS.md",
            ViolationReason::ProtectedPath,
            Some("Reviewed rule update"),
            None,
        )
        .unwrap();

        assert_ne!(appr.content_sha256, "DELETED");
        assert!(appr.git_blob_oid.is_some());
        // Mirror lives inside .git/, never polluting git status
        let mirror = repo.join(".git").join(GIT_APPROVAL_MIRROR_FILE);
        assert!(mirror.is_file());
        let mirror_text = fs::read_to_string(&mirror).unwrap();
        assert!(mirror_text.contains(&format!("{}\tagents.md", appr.git_blob_oid.as_deref().unwrap())));

        // Subsequent edit changes hash -> syncing mirror drops stale hash automatically
        fs::write(repo.join("AGENTS.md"), "# v3 sneaky\n").unwrap();
        let all = load_approvals(&app_data, "proj1");
        sync_git_approval_mirror(&repo, "wt-main", &all);
        assert!(!mirror.exists());

        // Safe revert restores tracked file to HEAD (# v1)
        let rev = revert_tracked_file(&repo, "AGENTS.md").unwrap();
        assert!(rev.reverted);
        assert_eq!(
            fs::read_to_string(repo.join("AGENTS.md"))
                .unwrap()
                .replace("\r\n", "\n"),
            "# v1\n"
        );

        // Untracked file revert is refused
        fs::write(repo.join("NEW_FILE.md"), "keep me\n").unwrap();
        assert_eq!(
            revert_tracked_file(&repo, "NEW_FILE.md").unwrap_err(),
            "GOVERNANCE_REVERT_UNTRACKED"
        );
        assert!(repo.join("NEW_FILE.md").is_file());
    }

    #[test]
    fn ignored_tools_persists_and_blocks_builtin_guards() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            set_tool_ignored(tmp.path(), "proj1", "protected-paths", true).unwrap_err(),
            "GOVERNANCE_TOOL_INVALID"
        );
        let list = set_tool_ignored(tmp.path(), "proj1", "deslop-please", true).unwrap();
        assert_eq!(list, vec!["deslop-please"]);
        let list2 = set_tool_ignored(tmp.path(), "proj1", "deslop-please", false).unwrap();
        assert!(list2.is_empty());
    }
}
