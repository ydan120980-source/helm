//! Protected governance paths policy (`.helm/policy.json`) and deterministic
//! Git working-tree / branch-diff verification (separation of review vs. edit).

use crate::models::{ProtectedPathsPolicy, ProtectedViolation, TaskContract, ViolationReason};
use crate::runner::{find_executable, run_command, RunSpec};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path};
use std::time::Duration;

pub const POLICY_REL_PATH: &str = ".helm/policy.json";

pub fn default_protected_paths() -> Vec<String> {
    [
        "AGENTS.md",
        "CLAUDE.md",
        "GEMINI.md",
        "REVIEW.md",
        ".helm/policy.json",
        ".deslop-please.allow",
        "lefthook.yml",
        ".lefthook.yml",
        ".github/workflows/**",
        "tests/m1/architecture-guards.test.js",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

pub fn default_policy() -> ProtectedPathsPolicy {
    ProtectedPathsPolicy {
        version: 1,
        protected_paths: default_protected_paths(),
        allow_protected_edits: false,
        max_diagnostics_in_prompt: 25,
    }
}

pub fn normalize_repo_rel_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    let clean = trimmed.trim_start_matches("./").trim_start_matches('/');
    if clean.is_empty() || clean.contains('\0') {
        return None;
    }
    if clean.len() >= 2 && clean.as_bytes()[0].is_ascii_alphabetic() && clean.as_bytes()[1] == b':' {
        return None;
    }
    for comp in Path::new(clean).components() {
        match comp {
            Component::Normal(_) => {}
            _ => return None,
        }
    }
    Some(clean.to_owned())
}

pub fn sanitize_pattern_list(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for item in raw {
        if let Some(norm) = normalize_repo_rel_path(item) {
            let key = norm.to_ascii_lowercase();
            if seen.insert(key) {
                out.push(norm);
            }
        }
    }
    out
}

pub fn load_policy(repo_root: &Path) -> ProtectedPathsPolicy {
    let path = repo_root.join(".helm").join("policy.json");
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return default_policy();
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 256 * 1024 {
        return default_policy();
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return default_policy();
    };
    let Ok(mut parsed) = serde_json::from_str::<ProtectedPathsPolicy>(&raw) else {
        return default_policy();
    };
    if parsed.protected_paths.is_empty() {
        parsed.protected_paths = default_protected_paths();
    } else {
        parsed.protected_paths = sanitize_pattern_list(&parsed.protected_paths);
    }
    if parsed.max_diagnostics_in_prompt == 0 || parsed.max_diagnostics_in_prompt > 80 {
        parsed.max_diagnostics_in_prompt = 25;
    }
    parsed
}

pub fn save_policy(repo_root: &Path, mut policy: ProtectedPathsPolicy) -> Result<ProtectedPathsPolicy, String> {
    if !repo_root.is_dir() {
        return Err("PROJECT_NOT_FOUND".to_owned());
    }
    policy.version = 1;
    policy.protected_paths = sanitize_pattern_list(&policy.protected_paths);
    if policy.protected_paths.is_empty() {
        policy.protected_paths = default_protected_paths();
    }
    policy.max_diagnostics_in_prompt = policy.max_diagnostics_in_prompt.clamp(5, 80);

    let helm_dir = repo_root.join(".helm");
    if let Ok(meta) = fs::symlink_metadata(&helm_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("GOVERNANCE_PATH_REJECTED".to_owned());
        }
    } else {
        fs::create_dir_all(&helm_dir).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    }

    let target = helm_dir.join("policy.json");
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err("GOVERNANCE_PATH_REJECTED".to_owned());
        }
    }

    let tmp = helm_dir.join("policy.json.tmp");
    let body = serde_json::to_string_pretty(&policy).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    fs::write(&tmp, format!("{body}\n")).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    fs::rename(&tmp, &target).map_err(|_| {
        let _ = fs::remove_file(&tmp);
        "GOVERNANCE_WRITE_FAILED".to_owned()
    })?;
    Ok(policy)
}

/// Glob matcher supporting `*`, `**`, and `?` over normalized forward-slash relative paths.
/// Case-insensitive on Windows to prevent case-bypass on NTFS.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let norm_pat = pattern.replace('\\', "/");
    let norm_path = path.replace('\\', "/");
    let (p_str, s_str) = if cfg!(windows) {
        (norm_pat.to_ascii_lowercase(), norm_path.to_ascii_lowercase())
    } else {
        (norm_pat, norm_path)
    };
    let p_segs: Vec<&str> = p_str.split('/').filter(|s| !s.is_empty()).collect();
    let s_segs: Vec<&str> = s_str.split('/').filter(|s| !s.is_empty()).collect();
    match_segments(&p_segs, &s_segs)
}

fn match_segments(p: &[&str], s: &[&str]) -> bool {
    if p.is_empty() {
        return s.is_empty();
    }
    if p[0] == "**" {
        if match_segments(&p[1..], s) {
            return true;
        }
        return !s.is_empty() && match_segments(p, &s[1..]);
    }
    if s.is_empty() {
        return false;
    }
    if match_wildcard(p[0].as_bytes(), s[0].as_bytes()) {
        match_segments(&p[1..], &s[1..])
    } else {
        false
    }
}

fn match_wildcard(pat: &[u8], text: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;
    while ti < text.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

#[derive(Debug, Clone, Default)]
pub struct GitChangeSnapshot {
    pub is_git: bool,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub dirty_fingerprint: String,
    pub changed_files: Vec<(String, String)>, // (rel_path, source: staged|unstaged|untracked|branch_diff)
}

pub fn collect_worktree_changes(worktree: &Path, base_sha: Option<&str>) -> GitChangeSnapshot {
    let Some(git_exe) = find_executable(&["git.exe", "git"], &[]) else {
        return GitChangeSnapshot {
            dirty_fingerprint: "no-git".to_owned(),
            ..Default::default()
        };
    };
    let never = || false;

    let mut head_spec = RunSpec::new(
        git_exe.clone(),
        vec!["rev-parse".to_owned(), "HEAD".to_owned()],
        worktree.to_path_buf(),
    );
    head_spec.timeout = Duration::from_secs(5);
    let head_out = run_command(&head_spec, &never).ok();
    let head_sha = head_out
        .as_ref()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_owned())
        .filter(|s| s.len() >= 7 && s.bytes().all(|b| b.is_ascii_hexdigit()));

    let mut branch_spec = RunSpec::new(
        git_exe.clone(),
        vec!["symbolic-ref".to_owned(), "--short".to_owned(), "HEAD".to_owned()],
        worktree.to_path_buf(),
    );
    branch_spec.timeout = Duration::from_secs(5);
    let branch = run_command(&branch_spec, &never)
        .ok()
        .filter(|o| o.success())
        .map(|o| o.stdout.trim().to_owned())
        .filter(|s| !s.is_empty());

    let mut status_spec = RunSpec::new(
        git_exe.clone(),
        vec![
            "-c".to_owned(),
            "core.quotepath=false".to_owned(),
            "status".to_owned(),
            "--porcelain=v1".to_owned(),
            "-uall".to_owned(),
            "-z".to_owned(),
        ],
        worktree.to_path_buf(),
    );
    status_spec.timeout = Duration::from_secs(8);
    let status_out = run_command(&status_spec, &never).ok();
    let Some(status) = status_out.filter(|o| o.success()) else {
        return GitChangeSnapshot {
            is_git: head_sha.is_some(),
            branch,
            head_sha: head_sha.clone(),
            dirty_fingerprint: head_sha.unwrap_or_else(|| "non-git".to_owned()),
            changed_files: Vec::new(),
        };
    };

    let mut changed_files: Vec<(String, String)> = Vec::new();
    let mut fp_lines: Vec<String> = Vec::new();
    let mut seen_changed: BTreeSet<String> = BTreeSet::new();
    let tokens: Vec<&str> = status.stdout.split('\0').collect();
    let mut idx = 0usize;
    while idx < tokens.len() {
        let entry = tokens[idx];
        idx += 1;
        if entry.len() < 4 {
            continue;
        }
        let bytes = entry.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let path_raw = &entry[3..];
        let source = if x == '?' && y == '?' {
            "untracked"
        } else if x != ' ' {
            "staged"
        } else {
            "unstaged"
        };
        fp_lines.push(format!("{x}{y} {path_raw}"));
        if let Some(norm) = normalize_repo_rel_path(path_raw) {
            if seen_changed.insert(norm.to_ascii_lowercase()) {
                changed_files.push((norm, source.to_owned()));
            }
        }
        // In `git status --porcelain=v1 -z`, renames/copies (`R` or `C`) emit the original
        // path as the immediately following NUL-terminated token. Capture BOTH so `git mv`
        // can never move a protected file out of sight.
        if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            if let Some(orig_raw) = tokens.get(idx).copied() {
                idx += 1;
                if !orig_raw.is_empty() {
                    fp_lines.push(format!("{x}{y}<- {orig_raw}"));
                    if let Some(orig_norm) = normalize_repo_rel_path(orig_raw) {
                        if seen_changed.insert(orig_norm.to_ascii_lowercase()) {
                            changed_files.push((orig_norm, source.to_owned()));
                        }
                    }
                }
            }
        }
    }

    if let (Some(base), Some(head)) = (base_sha, head_sha.as_deref()) {
        if !base.is_empty() && base != head && base.bytes().all(|b| b.is_ascii_hexdigit()) {
            let mut diff_spec = RunSpec::new(
                git_exe,
                vec![
                    "-c".to_owned(),
                    "core.quotepath=false".to_owned(),
                    "diff".to_owned(),
                    "--no-renames".to_owned(),
                    "--name-only".to_owned(),
                    "-z".to_owned(),
                    format!("{base}..{head}"),
                ],
                worktree.to_path_buf(),
            );
            diff_spec.timeout = Duration::from_secs(8);
            if let Ok(diff_out) = run_command(&diff_spec, &never) {
                if diff_out.success() {
                    for token in diff_out.stdout.split('\0') {
                        if token.is_empty() {
                            continue;
                        }
                        if let Some(norm) = normalize_repo_rel_path(token) {
                            if seen_changed.insert(norm.to_ascii_lowercase()) {
                                changed_files.push((norm, "branch_diff".to_owned()));
                            }
                        }
                    }
                }
            }
        }
    }

    fp_lines.sort();
    let mut hasher = Sha256::new();
    hasher.update(head_sha.as_deref().unwrap_or("unborn").as_bytes());
    hasher.update(b"\n");
    for line in &fp_lines {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
    }
    // Mix working-tree file content/metadata into `dirty_fingerprint` so subsequent edits to
    // an already-dirty file immediately invalidate prior evidence (`latest_matches_head`).
    let mut wt_paths: Vec<&str> = changed_files
        .iter()
        .filter(|(_, src)| src != "branch_diff")
        .map(|(p, _)| p.as_str())
        .collect();
    wt_paths.sort();
    wt_paths.dedup();
    for rel in wt_paths.into_iter().take(200) {
        hasher.update(b"F:");
        hasher.update(rel.as_bytes());
        hasher.update(b":");
        let full = worktree.join(rel);
        match fs::symlink_metadata(&full) {
            Ok(meta) if meta.is_file() => {
                let len = meta.len();
                hasher.update(len.to_le_bytes());
                if len <= 256 * 1024 {
                    if let Ok(bytes) = fs::read(&full) {
                        let mut fh = Sha256::new();
                        fh.update(&bytes);
                        hasher.update(fh.finalize());
                    }
                } else if let Ok(modified) = meta.modified() {
                    if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                        hasher.update(dur.as_nanos().to_le_bytes());
                    }
                }
            }
            Ok(meta) if meta.file_type().is_symlink() => {
                hasher.update(b"symlink");
            }
            Ok(_) => {
                hasher.update(b"dir");
            }
            Err(_) => {
                hasher.update(b"missing");
            }
        }
        hasher.update(b"\n");
    }
    let hex = format!("{:x}", hasher.finalize());

    GitChangeSnapshot {
        is_git: true,
        branch,
        head_sha,
        dirty_fingerprint: hex[..16].to_owned(),
        changed_files,
    }
}

pub fn evaluate_violations(
    changed_files: &[(String, String)],
    policy: &ProtectedPathsPolicy,
    contract: Option<&TaskContract>,
) -> Vec<ProtectedViolation> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();

    for (path, source) in changed_files {
        if !policy.allow_protected_edits
            && policy.protected_paths.iter().any(|pat| glob_match(pat, path))
        {
            let key = format!("protected:{}", path.to_ascii_lowercase());
            if seen.insert(key) {
                out.push(ProtectedViolation {
                    path: path.clone(),
                    reason: ViolationReason::ProtectedPath,
                    source: source.clone(),
                });
            }
        }

        if let Some(c) = contract {
            if c.forbidden_paths.iter().any(|pat| glob_match(pat, path)) {
                let key = format!("forbidden:{}", path.to_ascii_lowercase());
                if seen.insert(key) {
                    out.push(ProtectedViolation {
                        path: path.clone(),
                        reason: ViolationReason::ForbiddenPath,
                        source: source.clone(),
                    });
                }
            } else if !c.allowed_paths.is_empty()
                && !c.allowed_paths.iter().any(|pat| glob_match(pat, path))
            {
                let key = format!("outside:{}", path.to_ascii_lowercase());
                if seen.insert(key) {
                    out.push(ProtectedViolation {
                        path: path.clone(),
                        reason: ViolationReason::OutsideAllowedPaths,
                        source: source.clone(),
                    });
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matching_handles_single_and_double_stars() {
        assert!(glob_match(".github/workflows/**", ".github/workflows/ci.yml"));
        assert!(glob_match(".github/workflows/**", ".github/workflows/sub/release.yml"));
        assert!(glob_match("src/**/*.ts", "src/a/b/c.ts"));
        assert!(glob_match("src/**/*.ts", "src/index.ts"));
        assert!(!glob_match("src/*.ts", "src/a/index.ts"));
        assert!(glob_match("AGENTS.md", "AGENTS.md"));
        if cfg!(windows) {
            assert!(glob_match("REVIEW.md", "review.md"));
        }
    }

    #[test]
    fn violation_evaluator_flags_protected_forbidden_and_out_of_scope_paths() {
        let policy = default_policy();
        let contract = TaskContract {
            schema_version: "helm.contract/v1".to_owned(),
            task_id: "t1".to_owned(),
            title: "Test".to_owned(),
            goal: "Stay inside ui/".to_owned(),
            stage: crate::models::ContractStage::Implement,
            base_sha: None,
            allowed_paths: vec!["ui/**".to_owned()],
            forbidden_paths: vec!["src-tauri/tauri.conf.json".to_owned()],
            acceptance: Vec::new(),
            contract_digest: "abc".to_owned(),
            created_at: "2026-12-06T00:00:00Z".to_owned(),
            updated_at: "2026-12-06T00:00:00Z".to_owned(),
        };
        let changes = vec![
            ("REVIEW.md".to_owned(), "unstaged".to_owned()),
            ("src-tauri/tauri.conf.json".to_owned(), "staged".to_owned()),
            ("crates/usage-engine/src/lib.rs".to_owned(), "unstaged".to_owned()),
            ("ui/src/app.tsx".to_owned(), "unstaged".to_owned()),
        ];
        let violations = evaluate_violations(&changes, &policy, Some(&contract));
        assert!(violations
            .iter()
            .any(|v| v.path == "REVIEW.md" && v.reason == ViolationReason::ProtectedPath));
        assert!(violations
            .iter()
            .any(|v| v.path == "src-tauri/tauri.conf.json" && v.reason == ViolationReason::ForbiddenPath));
        assert!(violations.iter().any(|v| {
            v.path == "crates/usage-engine/src/lib.rs"
                && v.reason == ViolationReason::OutsideAllowedPaths
        }));
        assert!(!violations.iter().any(|v| v.path == "ui/src/app.tsx"));
    }

    #[test]
    fn collects_git_mv_source_chinese_paths_spaces_and_dirty_content_fingerprint() {
        use std::process::Command;

        fn git(dir: &Path, args: &[&str]) {
            let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir_all(repo.join("docs")).unwrap();
        assert!(Command::new("git").args(["init", "-b", "main"]).arg(&repo).status().unwrap().success());
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        fs::write(repo.join("AGENTS.md"), "# rules\n").unwrap();
        fs::write(repo.join("docs/中文规范.md"), "v1\n").unwrap();
        fs::write(repo.join("docs/my rules.md"), "v1\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "init"]);
        let base = collect_worktree_changes(&repo, None).head_sha.unwrap();

        // 1. Staged `git mv AGENTS.md moved.md` must still report AGENTS.md!
        git(&repo, &["mv", "AGENTS.md", "moved.md"]);
        let snap_staged_mv = collect_worktree_changes(&repo, Some(&base));
        assert!(snap_staged_mv.changed_files.iter().any(|(p, _)| p == "AGENTS.md"));
        assert!(snap_staged_mv.changed_files.iter().any(|(p, _)| p == "moved.md"));
        let violations = evaluate_violations(&snap_staged_mv.changed_files, &default_policy(), None);
        assert!(violations.iter().any(|v| v.path == "AGENTS.md" && v.reason == ViolationReason::ProtectedPath));

        // 2. Committed `git mv` compared against `base_sha` must ALSO report AGENTS.md via `--no-renames`!
        git(&repo, &["commit", "-m", "rename agents"]);
        let snap_branch_mv = collect_worktree_changes(&repo, Some(&base));
        assert!(snap_branch_mv.changed_files.iter().any(|(p, _)| p == "AGENTS.md"));

        // 3. Chinese filename & spaced filename must not be octal-escaped, and re-editing an
        // already-dirty file must produce a new `dirty_fingerprint`!
        fs::write(repo.join("docs/中文规范.md"), "v2\n").unwrap();
        fs::write(repo.join("docs/my rules.md"), "v2\n").unwrap();
        let snap1 = collect_worktree_changes(&repo, None);
        assert!(snap1.changed_files.iter().any(|(p, _)| p == "docs/中文规范.md"));
        assert!(snap1.changed_files.iter().any(|(p, _)| p == "docs/my rules.md"));

        fs::write(repo.join("docs/中文规范.md"), "v3-modified-again\n").unwrap();
        let snap2 = collect_worktree_changes(&repo, None);
        assert_ne!(snap1.dirty_fingerprint, snap2.dirty_fingerprint);
    }
}
