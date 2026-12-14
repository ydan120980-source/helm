use super::paths::{normalize_path, run_git_safe, worktree_id_for_path};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktreeInfo {
    pub id: String,
    pub path: String,
    pub name: String,
    pub branch: Option<String>,
    pub head: String,
    pub detached: bool,
    pub is_main: bool,
    pub locked: bool,
    pub prunable: bool,
    pub dirty_files: Vec<String>,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub untracked_count: usize,
    pub unmerged_files: Vec<String>,
    pub ahead: usize,
    pub behind: usize,
    pub base_changed_files: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktreeConflict {
    pub kind: &'static str,
    pub severity: &'static str,
    pub summary: String,
    pub files: Vec<String>,
    pub worktree_ids: Vec<String>,
    pub branches: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitWorkingFile {
    pub path: String,
    pub status: &'static str,
    pub staged: bool,
    pub unstaged: bool,
    pub added: usize,
    pub removed: usize,
}


pub(super) struct ParsedWorktree {
    pub(super) path: PathBuf,
    pub(super) head: String,
    pub(super) branch: Option<String>,
    pub(super) detached: bool,
    pub(super) bare: bool,
    pub(super) locked: bool,
    pub(super) prunable: bool,
}

pub(super) fn parse_worktree_list(output: &str) -> Vec<ParsedWorktree> {
    let mut entries = Vec::new();
    let mut current: Option<ParsedWorktree> = None;
    for raw in output.lines() {
        let line = raw.trim_end();
        if line.is_empty() {
            if let Some(wt) = current.take() {
                entries.push(wt);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("worktree ") {
            if let Some(wt) = current.take() {
                entries.push(wt);
            }
            current = Some(ParsedWorktree {
                path: PathBuf::from(rest.trim()),
                head: String::new(),
                branch: None,
                detached: false,
                bare: false,
                locked: false,
                prunable: false,
            });
        } else if let Some(wt) = current.as_mut() {
            if let Some(h) = line.strip_prefix("HEAD ") {
                wt.head = h.trim().to_owned();
            } else if let Some(b) = line.strip_prefix("branch ") {
                wt.branch = Some(
                    b.trim()
                        .strip_prefix("refs/heads/")
                        .unwrap_or(b.trim())
                        .to_owned(),
                );
            } else if line == "detached" {
                wt.detached = true;
            } else if line == "bare" {
                wt.bare = true;
            } else if line == "locked" || line.starts_with("locked ") {
                wt.locked = true;
            } else if line == "prunable" || line.starts_with("prunable ") {
                wt.prunable = true;
            }
        }
    }
    if let Some(wt) = current {
        entries.push(wt);
    }
    entries
}

pub(super) struct ParsedStatus {
    pub(super) branch: Option<String>,
    pub(super) ahead: usize,
    pub(super) behind: usize,
    pub(super) staged_count: usize,
    pub(super) unstaged_count: usize,
    pub(super) untracked_count: usize,
    pub(super) dirty_files: Vec<String>,
    pub(super) unmerged_files: Vec<String>,
    pub(super) items: Vec<GitWorkingFile>,
}

pub(super) fn parse_track_number(text: &str, keyword: &str) -> usize {
    let Some(pos) = text.find(keyword) else {
        return 0;
    };
    let digits: String = text[pos + keyword.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().unwrap_or(0)
}

pub(super) fn parse_porcelain_status(output: &str) -> ParsedStatus {
    let mut branch = None;
    let mut ahead = 0;
    let mut behind = 0;
    let mut staged_count = 0;
    let mut unstaged_count = 0;
    let mut untracked_count = 0;
    let mut dirty_files = Vec::new();
    let mut unmerged_files = Vec::new();
    let mut items = Vec::new();

    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix("## ") {
            ahead = parse_track_number(header, "ahead ");
            behind = parse_track_number(header, "behind ");
            let br_part = header.split("...").next().unwrap_or("").trim();
            if !br_part.starts_with("No commits yet") && !br_part.starts_with("HEAD") && !br_part.is_empty() {
                branch = Some(br_part.to_owned());
            }
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let bytes = line.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let raw_path = &line[3..];
        let path_part = raw_path
            .rsplit_once(" -> ")
            .map_or(raw_path, |(_, rhs)| rhs)
            .trim_matches('"')
            .to_owned();
        dirty_files.push(path_part.clone());

        let is_unmerged = x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D');
        let is_untracked = x == '?' && y == '?';
        if is_unmerged {
            unmerged_files.push(path_part.clone());
        }
        if is_untracked {
            untracked_count += 1;
        } else {
            if x != ' ' {
                staged_count += 1;
            }
            if y != ' ' {
                unstaged_count += 1;
            }
        }
        let status = if is_unmerged {
            "unmerged"
        } else if is_untracked {
            "untracked"
        } else if x == 'A' || y == 'A' {
            "add"
        } else if x == 'D' || y == 'D' {
            "delete"
        } else if x == 'R' || y == 'R' {
            "rename"
        } else {
            "edit"
        };
        items.push(GitWorkingFile {
            path: path_part,
            status,
            staged: !is_untracked && x != ' ',
            unstaged: !is_untracked && y != ' ',
            added: 0,
            removed: 0,
        });
    }

    ParsedStatus {
        branch,
        ahead,
        behind,
        staged_count,
        unstaged_count,
        untracked_count,
        dirty_files,
        unmerged_files,
        items,
    }
}

pub fn detect_worktree_conflicts(
    worktrees: &[GitWorktreeInfo],
    base_branch: Option<&str>,
) -> Vec<GitWorktreeConflict> {
    let mut conflicts = Vec::new();
    for wt in worktrees {
        if !wt.unmerged_files.is_empty() {
            conflicts.push(GitWorktreeConflict {
                kind: "unmerged",
                severity: "error",
                summary: format!(
                    "工作树「{}」存在 {} 个未解决的合并冲突文件",
                    wt.name,
                    wt.unmerged_files.len()
                ),
                files: wt.unmerged_files.iter().take(30).cloned().collect(),
                worktree_ids: vec![wt.id.clone()],
                branches: wt.branch.iter().cloned().collect(),
            });
        }
    }

    let mut dirty_owners: HashMap<&str, Vec<&GitWorktreeInfo>> = HashMap::new();
    for wt in worktrees {
        for file in &wt.dirty_files {
            dirty_owners.entry(file.as_str()).or_default().push(wt);
        }
    }
    let mut dirty_groups: BTreeMap<String, (Vec<&GitWorktreeInfo>, Vec<String>)> = BTreeMap::new();
    for (file, owners) in dirty_owners {
        if owners.len() < 2 {
            continue;
        }
        let mut ids: Vec<&str> = owners.iter().map(|w| w.id.as_str()).collect();
        ids.sort();
        let key = ids.join("|");
        let entry = dirty_groups
            .entry(key)
            .or_insert_with(|| (owners.clone(), Vec::new()));
        entry.1.push(file.to_owned());
    }
    for (owners, mut files) in dirty_groups.into_values() {
        files.sort();
        let names: Vec<String> = owners
            .iter()
            .map(|o| o.branch.clone().unwrap_or_else(|| o.name.clone()))
            .collect();
        conflicts.push(GitWorktreeConflict {
            kind: "dirty-overlap",
            severity: "error",
            summary: format!("{} 正在同时修改 {} 个相同文件", names.join(" 与 "), files.len()),
            files: files.into_iter().take(40).collect(),
            worktree_ids: owners.iter().map(|o| o.id.clone()).collect(),
            branches: owners
                .iter()
                .map(|o| o.branch.clone().unwrap_or_else(|| "(detached)".to_owned()))
                .collect(),
        });
    }

    let mut branch_owners: HashMap<&str, Vec<&GitWorktreeInfo>> = HashMap::new();
    for wt in worktrees {
        let Some(ref br) = wt.branch else {
            continue;
        };
        if Some(br.as_str()) == base_branch {
            continue;
        }
        for file in &wt.base_changed_files {
            branch_owners.entry(file.as_str()).or_default().push(wt);
        }
    }
    let mut branch_groups: BTreeMap<String, (Vec<&GitWorktreeInfo>, Vec<String>)> = BTreeMap::new();
    for (file, owners) in branch_owners {
        if owners.len() < 2 {
            continue;
        }
        let mut ids: Vec<&str> = owners.iter().map(|w| w.id.as_str()).collect();
        ids.sort();
        let key = ids.join("|");
        let entry = branch_groups
            .entry(key)
            .or_insert_with(|| (owners.clone(), Vec::new()));
        entry.1.push(file.to_owned());
    }
    for (owners, mut files) in branch_groups.into_values() {
        files.sort();
        let names: Vec<String> = owners
            .iter()
            .map(|o| o.branch.clone().unwrap_or_else(|| o.name.clone()))
            .collect();
        conflicts.push(GitWorktreeConflict {
            kind: "branch-overlap",
            severity: "warning",
            summary: format!(
                "分支 {} 相对 {} 修改了 {} 个重叠文件（合并时可能冲突）",
                names.join(" 与 "),
                base_branch.unwrap_or("基准分支"),
                files.len()
            ),
            files: files.into_iter().take(40).collect(),
            worktree_ids: owners.iter().map(|o| o.id.clone()).collect(),
            branches: owners
                .iter()
                .map(|o| o.branch.clone().unwrap_or_else(|| o.name.clone()))
                .collect(),
        });
    }

    for wt in worktrees {
        if wt.detached && !wt.dirty_files.is_empty() {
            conflicts.push(GitWorktreeConflict {
                kind: "detached",
                severity: "warning",
                summary: format!(
                    "工作树「{}」处于游离 HEAD 且有 {} 个未提交改动",
                    wt.name,
                    wt.dirty_files.len()
                ),
                files: wt.dirty_files.iter().take(20).cloned().collect(),
                worktree_ids: vec![wt.id.clone()],
                branches: Vec::new(),
            });
        }
        if wt.ahead > 0 && wt.behind > 0 {
            conflicts.push(GitWorktreeConflict {
                kind: "diverged",
                severity: "warning",
                summary: format!(
                    "工作树「{}」({}) 与上游分叉：领先 {}、落后 {}",
                    wt.name,
                    wt.branch.as_deref().unwrap_or("HEAD"),
                    wt.ahead,
                    wt.behind
                ),
                files: Vec::new(),
                worktree_ids: vec![wt.id.clone()],
                branches: wt.branch.iter().cloned().collect(),
            });
        }
    }
    conflicts
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCreateRequest {
    pub branch: String,
    pub base_branch: Option<String>,
    pub dir_name: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCreateResult {
    pub worktree_id: String,
    pub path: String,
    pub branch: String,
}

pub fn create_worktree_detailed(
    root: &Path,
    project_id: &str,
    req: &WorktreeCreateRequest,
) -> Result<WorktreeCreateResult, String> {
    let path = create_worktree(root, req)?;
    let worktree_id = worktree_id_for_path(project_id, Path::new(&path));
    Ok(WorktreeCreateResult {
        worktree_id,
        path,
        branch: req.branch.trim().to_owned(),
    })
}

pub fn create_worktree(root: &Path, req: &WorktreeCreateRequest) -> Result<String, String> {
    let branch = req.branch.trim();
    if branch.is_empty() || branch.starts_with('-') {
        return Err("PROJECT_BRANCH_INVALID".to_owned());
    }
    let check = run_git_safe(&["check-ref-format", "--branch", branch], Some(root));
    if !check.ok {
        return Err("PROJECT_BRANCH_INVALID".to_owned());
    }
    let raw_slug = req
        .dir_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(branch);
    let slug: String = raw_slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches(|c| c == '-' || c == '.')
        .chars()
        .take(48)
        .collect();
    let slug = if slug.is_empty() { "worktree" } else { slug.as_str() };
    let abs_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let base_name = abs_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo");
    let parent = abs_root.parent().ok_or_else(|| "PROJECT_PATH_REJECTED".to_owned())?;
    let target = parent.join(format!("{base_name}-{slug}"));
    if target.exists() {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let target_raw = target.to_string_lossy();
    let target_s = if let Some(unc) = target_raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(stripped) = target_raw.strip_prefix(r"\\?\") {
        stripped.to_owned()
    } else {
        target_raw.into_owned()
    };
    let root_s = root.to_string_lossy().to_string();
    let branch_ref = format!("refs/heads/{branch}");
    let exists = run_git_safe(
        &["-C", &root_s, "show-ref", "--verify", "--quiet", &branch_ref],
        Some(root),
    );
    let base = req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));
    let mut args = vec!["-C", root_s.as_str(), "worktree", "add"];
    if exists.ok {
        args.push(target_s.as_str());
        args.push(branch);
    } else {
        args.push("-b");
        args.push(branch);
        args.push(target_s.as_str());
        if let Some(b) = base {
            args.push(b);
        }
    }
    let res = run_git_safe(&args, Some(root));
    if !res.ok {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    Ok(target_s)
}

pub fn remove_worktree(
    root: &Path,
    wt_path: &Path,
    main_path: &Path,
    force: bool,
) -> Result<(), String> {
    if normalize_path(wt_path) == normalize_path(main_path) {
        return Err("PROJECT_WORKTREE_MAIN".to_owned());
    }
    let root_s = root.to_string_lossy().to_string();
    let wt_s = wt_path.to_string_lossy().to_string();
    let mut args = vec!["-C", root_s.as_str(), "worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push("--");
    args.push(wt_s.as_str());
    let res = run_git_safe(&args, Some(root));
    if !res.ok {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    Ok(())
}
