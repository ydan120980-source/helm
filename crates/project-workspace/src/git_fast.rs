use super::paths::{file_mtime_ms, normalize_path, parse_git_remote_repo, run_cli, worktree_id_for_path};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn git_common_dir_fast(dir: &Path) -> (bool, Option<String>) {
    if !dir.is_dir() {
        return (false, None);
    }
    let mut cur: Option<&Path> = Some(dir);
    for _ in 0..32 {
        let Some(c) = cur else { break };
        let dot_git = c.join(".git");
        if let Ok(meta) = fs::symlink_metadata(&dot_git) {
            if meta.is_dir() {
                let common_file = dot_git.join("commondir");
                if common_file.is_file() {
                    if let Ok(rel) = fs::read_to_string(&common_file) {
                        let rel = rel.trim();
                        if !rel.is_empty() {
                            let target = dot_git.join(rel);
                            if target.is_dir() {
                                return (true, Some(normalize_path(&target)));
                            }
                        }
                    }
                }
                return (true, Some(normalize_path(&dot_git)));
            }
            if meta.is_file() {
                if let Ok(text) = fs::read_to_string(&dot_git) {
                    if let Some(first_line) = text.lines().next() {
                        let trimmed = first_line.trim();
                        if trimmed.len() > 7 && trimmed[..7].eq_ignore_ascii_case("gitdir:") {
                            let raw_git = trimmed[7..].trim();
                            if !raw_git.is_empty() {
                                let git_dir = if Path::new(raw_git).is_absolute() {
                                    PathBuf::from(raw_git)
                                } else {
                                    c.join(raw_git)
                                };
                                let common_file = git_dir.join("commondir");
                                if common_file.is_file() {
                                    if let Ok(rel) = fs::read_to_string(&common_file) {
                                        let rel = rel.trim();
                                        if !rel.is_empty() {
                                            let common_target = git_dir.join(rel);
                                            if common_target.is_dir() {
                                                return (true, Some(normalize_path(&common_target)));
                                            }
                                        }
                                    }
                                }
                                if git_dir.is_dir() {
                                    return (true, Some(normalize_path(&git_dir)));
                                }
                            }
                        }
                    }
                }
                return (true, None);
            }
        }
        cur = c.parent();
    }
    (false, None)
}

pub fn git_common_dir(dir: &Path) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    let (found_dot_git, fast) = git_common_dir_fast(dir);
    if let Some(cd) = fast {
        return Some(cd);
    }
    if !found_dot_git {
        return None;
    }
    let dir_str = dir.to_string_lossy();
    let res = run_cli(
        "git",
        &["-C", &dir_str, "rev-parse", "--path-format=absolute", "--git-common-dir"],
        Some(dir),
    );
    let raw = if res.ok && !res.stdout.trim().is_empty() {
        res.stdout.trim().to_owned()
    } else {
        let fallback = run_cli("git", &["-C", &dir_str, "rev-parse", "--git-common-dir"], Some(dir));
        if !fallback.ok || fallback.stdout.trim().is_empty() {
            return None;
        }
        fallback.stdout.trim().to_owned()
    };
    let abs = if Path::new(&raw).is_absolute() {
        PathBuf::from(&raw)
    } else {
        dir.join(&raw)
    };
    Some(normalize_path(&abs))
}

pub struct FastGitSummary {
    pub root: PathBuf,
    pub branch: Option<String>,
    pub remote_repo: Option<String>,
    pub worktrees_by_id: HashMap<String, PathBuf>,
    pub worktree_paths: Vec<String>,
    pub worktree_count: usize,
    pub has_linked_worktrees: bool,
    pub state_stamp: u64,
}

pub fn fast_worktree_branch(wt_root: &Path) -> Option<String> {
    let dot_git = wt_root.join(".git");
    let meta = fs::symlink_metadata(&dot_git).ok()?;
    let git_dir = if meta.is_dir() {
        dot_git
    } else if meta.is_file() {
        let text = fs::read_to_string(&dot_git).ok()?;
        let first = text.lines().next()?.trim();
        if first.len() <= 7 || !first[..7].eq_ignore_ascii_case("gitdir:") {
            return None;
        }
        let raw = first[7..].trim();
        if raw.is_empty() {
            return None;
        }
        if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            wt_root.join(raw)
        }
    } else {
        return None;
    };
    fs::read_to_string(git_dir.join("HEAD")).ok().and_then(|text| {
        let trimmed = text.trim();
        trimmed
            .strip_prefix("ref:")
            .map(str::trim)
            .and_then(|r| r.strip_prefix("refs/heads/"))
            .map(|b| b.trim().to_owned())
    })
}

/// Parses all GitHub/Git remote `owner/repo` pairs from a `.git/config` file, preferring `origin` first.
pub fn git_config_remote_repos(config_path: &Path) -> (Option<String>, Vec<String>) {
    let Ok(cfg) = fs::read_to_string(config_path) else {
        return (None, Vec::new());
    };
    let mut current_remote: Option<String> = None;
    let mut origin_repo: Option<String> = None;
    let mut all_repos: Vec<String> = Vec::new();
    for line in cfg.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            let inner = t[1..t.len() - 1].trim();
            if let Some(rest) = inner.strip_prefix("remote ") {
                let name = rest.trim().trim_matches('"').trim();
                current_remote = (!name.is_empty()).then(|| name.to_owned());
            } else {
                current_remote = None;
            }
            continue;
        }
        if current_remote.is_none() {
            continue;
        }
        if let Some(rest) = t.strip_prefix("url") {
            let rest = rest.trim_start();
            if let Some(url) = rest.strip_prefix('=') {
                let raw_url = url.trim();
                if let Some(repo) = parse_git_remote_repo(raw_url) {
                    if current_remote.as_deref() == Some("origin") && origin_repo.is_none() {
                        origin_repo = Some(repo.clone());
                    }
                    if !all_repos.iter().any(|r| r.eq_ignore_ascii_case(&repo)) {
                        all_repos.push(repo);
                    }
                } else if let Some(tail) = raw_url
                    .trim_end_matches('/')
                    .rsplit(['/', ':'])
                    .next()
                    .map(|s| s.trim_end_matches(".git").trim())
                    .filter(|s| !s.is_empty())
                {
                    let fallback = tail.to_owned();
                    if !all_repos.iter().any(|r| r.eq_ignore_ascii_case(&fallback)) {
                        all_repos.push(fallback);
                    }
                }
            }
        }
    }
    let preferred = origin_repo.or_else(|| all_repos.iter().find(|r| r.contains('/')).cloned());
    (preferred, all_repos)
}

pub fn fast_git_summary(common_dir: &str, fallback_root: &Path, project_id: &str) -> Option<FastGitSummary> {
    let common_path = Path::new(common_dir);
    if !common_path.is_dir() {
        return None;
    }
    let mut main_root = fallback_root.to_path_buf();
    if common_path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(".git"))
    {
        if let Some(parent) = common_path.parent() {
            if parent.is_dir() {
                main_root = parent.to_path_buf();
            }
        }
    }

    let branch = fs::read_to_string(common_path.join("HEAD"))
        .ok()
        .and_then(|text| {
            let trimmed = text.trim();
            trimmed
                .strip_prefix("ref:")
                .map(str::trim)
                .and_then(|r| r.strip_prefix("refs/heads/"))
                .map(|b| b.trim().to_owned())
        });

    let (remote_repo, _) = git_config_remote_repos(&common_path.join("config"));

    let mut worktrees_by_id = HashMap::new();
    let mut worktree_paths = Vec::new();
    let main_id = worktree_id_for_path(project_id, &main_root);
    worktrees_by_id.insert(main_id, main_root.clone());
    worktree_paths.push(main_root.to_string_lossy().to_string());

    let wt_dir = common_path.join("worktrees");
    let mut has_linked_worktrees = false;
    if wt_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&wt_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let gitdir_file = p.join("gitdir");
                let Ok(raw) = fs::read_to_string(&gitdir_file) else {
                    continue;
                };
                let raw = raw.trim();
                if raw.is_empty() {
                    continue;
                }
                let resolved_git = if Path::new(raw).is_absolute() {
                    PathBuf::from(raw)
                } else {
                    p.join(raw)
                };
                let wt_root = if resolved_git
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(".git"))
                {
                    resolved_git.parent().map_or(resolved_git.clone(), Path::to_path_buf)
                } else {
                    resolved_git
                };
                if wt_root.is_dir() {
                    has_linked_worktrees = true;
                    let wt_id = worktree_id_for_path(project_id, &wt_root);
                    if !worktrees_by_id.contains_key(&wt_id) {
                        worktree_paths.push(wt_root.to_string_lossy().to_string());
                        worktrees_by_id.insert(wt_id, wt_root);
                    }
                }
            }
        }
    }

    let mut state_stamp = 0u64;
    for name in ["HEAD", "index", "packed-refs"] {
        if let Ok(meta) = fs::symlink_metadata(common_path.join(name)) {
            state_stamp = state_stamp.max(file_mtime_ms(&meta));
        }
    }

    let worktree_count = worktree_paths.len();
    Some(FastGitSummary {
        root: main_root,
        branch,
        remote_repo,
        worktrees_by_id,
        worktree_paths,
        worktree_count,
        has_linked_worktrees,
        state_stamp,
    })
}
