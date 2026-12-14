use super::attribution::CommitAttributionInput;
use super::git_fast::git_common_dir;
use super::paths::{
    first_remote_url, is_sensitive_path, normalize_path, normalize_raw_path, now_iso,
    parse_git_remote_repo, run_git_safe, safe_resolve_inside, valid_git_hash,
    worktree_id_for_path, MAX_DIFF_BYTES,
};
use super::worktree::{
    detect_worktree_conflicts, parse_porcelain_status, parse_track_number, parse_worktree_list,
    GitWorkingFile, GitWorktreeConflict, GitWorktreeInfo, ParsedStatus, ParsedWorktree,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitBranchInfo {
    pub name: String,
    pub short_name: String,
    pub remote: bool,
    pub current: bool,
    pub head: String,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub worktree_id: Option<String>,
    pub last_commit_at: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitTagInfo {
    pub name: String,
    pub head: String,
    pub date: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitStashInfo {
    pub r#ref: String,
    pub message: String,
    pub branch: Option<String>,
    pub date: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitRefBadge {
    pub kind: &'static str,
    pub label: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitEdge {
    pub from: usize,
    pub to: usize,
    pub color: usize,
    pub kind: &'static str,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitNode {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub subject: String,
    pub refs: Vec<GitCommitRefBadge>,
    pub lane: usize,
    pub lanes_before: usize,
    pub lanes_after: usize,
    pub edges: Vec<GitCommitEdge>,
    pub color: usize,
}


#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitState {
    pub is_git: bool,
    pub project_id: String,
    pub active_worktree_id: Option<String>,
    pub base_branch: Option<String>,
    pub remote_url: Option<String>,
    pub remote_repo: Option<String>,
    pub worktrees: Vec<GitWorktreeInfo>,
    pub conflicts: Vec<GitWorktreeConflict>,
    pub branches: Vec<GitBranchInfo>,
    pub tags: Vec<GitTagInfo>,
    pub stashes: Vec<GitStashInfo>,
    pub commits: Vec<GitCommitNode>,
    pub changes: Vec<GitWorkingFile>,
    pub fetched_at: String,
}


pub struct RawCommitInput {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub subject: String,
    pub refs: Vec<GitCommitRefBadge>,
}

pub fn layout_commit_graph(raw: Vec<RawCommitInput>) -> Vec<GitCommitNode> {
    let mut active: Vec<Option<String>> = Vec::new();
    let mut lane_colors: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(raw.len());

    for commit in raw {
        let lane = if let Some(idx) = active.iter().position(|x| x.as_deref() == Some(&commit.hash)) {
            idx
        } else if let Some(idx) = active.iter().position(|x| x.is_none()) {
            active[idx] = Some(commit.hash.clone());
            idx
        } else {
            active.push(Some(commit.hash.clone()));
            active.len() - 1
        };

        let lanes_before = active.len().max(lane + 1);
        let color = *lane_colors.entry(commit.hash.clone()).or_insert(lane % 8);
        let mut edges = Vec::new();
        let mut next = active.clone();

        for (i, slot) in active.iter().enumerate() {
            if slot.as_deref() == Some(&commit.hash) {
                next[i] = None;
                if i != lane {
                    let c = *lane_colors.get(&commit.hash).unwrap_or(&(i % 8));
                    edges.push(GitCommitEdge {
                        from: i,
                        to: lane,
                        color: c,
                        kind: "merge",
                    });
                }
            }
        }

        if let Some(p0) = commit.parents.first() {
            if let Some(existing0) = next.iter().position(|x| x.as_deref() == Some(p0.as_str())) {
                edges.push(GitCommitEdge {
                    from: lane,
                    to: existing0,
                    color,
                    kind: "branch",
                });
            } else {
                next[lane] = Some(p0.clone());
                lane_colors.entry(p0.clone()).or_insert(color);
                edges.push(GitCommitEdge {
                    from: lane,
                    to: lane,
                    color,
                    kind: "straight",
                });
            }
            for pm in commit.parents.iter().skip(1) {
                if let Some(existing_m) = next.iter().position(|x| x.as_deref() == Some(pm.as_str())) {
                    let p_color = *lane_colors.get(pm).unwrap_or(&(existing_m % 8));
                    edges.push(GitCommitEdge {
                        from: lane,
                        to: existing_m,
                        color: p_color,
                        kind: "merge",
                    });
                } else {
                    let target = if let Some(idx) = next.iter().position(|x| x.is_none()) {
                        next[idx] = Some(pm.clone());
                        idx
                    } else {
                        next.push(Some(pm.clone()));
                        next.len() - 1
                    };
                    let p_color = *lane_colors.entry(pm.clone()).or_insert(target % 8);
                    edges.push(GitCommitEdge {
                        from: lane,
                        to: target,
                        color: p_color,
                        kind: "merge",
                    });
                }
            }
        }

        for (i, slot) in active.iter().enumerate() {
            if let Some(ref h) = slot {
                if h != &commit.hash {
                    let c = *lane_colors.get(h).unwrap_or(&(i % 8));
                    edges.push(GitCommitEdge {
                        from: i,
                        to: i,
                        color: c,
                        kind: "straight",
                    });
                }
            }
        }

        while matches!(next.last(), Some(None)) {
            next.pop();
        }
        let lanes_after = next.len().max(1);
        active = next;

        out.push(GitCommitNode {
            hash: commit.hash,
            short_hash: commit.short_hash,
            parents: commit.parents,
            author: commit.author,
            email: commit.email,
            date: commit.date,
            subject: commit.subject,
            refs: commit.refs,
            lane,
            lanes_before,
            lanes_after,
            edges,
            color,
        });
    }
    out
}

fn parse_refs_decoration(raw_refs: &str) -> Vec<GitCommitRefBadge> {
    let mut badges = Vec::new();
    for part in raw_refs.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(br) = token.strip_prefix("HEAD -> ") {
            badges.push(GitCommitRefBadge {
                kind: "head",
                label: "HEAD".to_owned(),
            });
            badges.push(GitCommitRefBadge {
                kind: "branch",
                label: br.trim().to_owned(),
            });
        } else if token == "HEAD" {
            badges.push(GitCommitRefBadge {
                kind: "head",
                label: "HEAD".to_owned(),
            });
        } else if let Some(tag) = token.strip_prefix("tag: ") {
            badges.push(GitCommitRefBadge {
                kind: "tag",
                label: tag.trim().to_owned(),
            });
        } else if token.contains('/') {
            badges.push(GitCommitRefBadge {
                kind: "remote",
                label: token.to_owned(),
            });
        } else {
            badges.push(GitCommitRefBadge {
                kind: "branch",
                label: token.to_owned(),
            });
        }
    }
    badges
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GitInspectOptions {
    pub worktree_id: Option<String>,
    pub branch: Option<String>,
    pub query: Option<String>,
    pub limit: Option<usize>,
}

pub fn inspect_project_git(root: &Path, project_id: &str, opts: &GitInspectOptions) -> GitState {
    if git_common_dir(root).is_none() {
        return GitState {
            is_git: false,
            project_id: project_id.to_owned(),
            active_worktree_id: None,
            base_branch: None,
            remote_url: None,
            remote_repo: None,
            worktrees: Vec::new(),
            conflicts: Vec::new(),
            branches: Vec::new(),
            tags: Vec::new(),
            stashes: Vec::new(),
            commits: Vec::new(),
            changes: Vec::new(),
            fetched_at: now_iso(),
        };
    }

    let root_s = root.to_string_lossy().into_owned();
    let (wt_res, br_res, tag_res, stash_res, remote_url) = std::thread::scope(|s| {
        let root_ref = root;
        let root_s_ref = root_s.as_str();
        let h_wt = s.spawn(move || {
            run_git_safe(
                &["-C", root_s_ref, "worktree", "list", "--porcelain"],
                Some(root_ref),
            )
        });
        let h_br = s.spawn(move || {
            run_git_safe(
                &[
                    "-C",
                    root_s_ref,
                    "for-each-ref",
                    "--count=400",
                    "--sort=-committerdate",
                    "--format=%(refname)\x1f%(refname:short)\x1f%(objectname)\x1f%(upstream:short)\x1f%(upstream:track)\x1f%(committerdate:iso-strict)",
                    "refs/heads",
                    "refs/remotes",
                ],
                Some(root_ref),
            )
        });
        let h_tag = s.spawn(move || {
            run_git_safe(
                &[
                    "-C",
                    root_s_ref,
                    "for-each-ref",
                    "--count=60",
                    "--sort=-creatordate",
                    "--format=%(refname:short)\x1f%(objectname)\x1f%(creatordate:iso-strict)",
                    "refs/tags",
                ],
                Some(root_ref),
            )
        });
        let h_stash = s.spawn(move || {
            run_git_safe(
                &["-C", root_s_ref, "stash", "list", "--format=%gd\x1f%s\x1f%aI"],
                Some(root_ref),
            )
        });
        let remote_url = first_remote_url(root_ref);
        (
            h_wt.join().unwrap_or_else(|_| run_git_safe(&["-C", root_s_ref, "worktree", "list", "--porcelain"], Some(root_ref))),
            h_br.join().unwrap_or_else(|_| run_git_safe(&["-C", root_s_ref, "for-each-ref", "--count=400", "refs/heads", "refs/remotes"], Some(root_ref))),
            h_tag.join().unwrap_or_else(|_| run_git_safe(&["-C", root_s_ref, "for-each-ref", "--count=60", "refs/tags"], Some(root_ref))),
            h_stash.join().unwrap_or_else(|_| run_git_safe(&["-C", root_s_ref, "stash", "list", "--format=%gd\x1f%s\x1f%aI"], Some(root_ref))),
            remote_url,
        )
    });
    let remote_repo = remote_url.as_deref().and_then(parse_git_remote_repo);

    let mut local_branches = BTreeSet::new();
    let mut branches = Vec::new();
    if br_res.ok {
        for line in br_res.stdout.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\x1f').collect();
            let full_ref = *parts.first().unwrap_or(&"");
            let short_name = *parts.get(1).unwrap_or(&"");
            if full_ref.is_empty() || short_name == "origin/HEAD" || full_ref.ends_with("/HEAD") {
                continue;
            }
            let remote = full_ref.starts_with("refs/remotes/");
            if !remote {
                local_branches.insert(short_name.to_owned());
            }
            let track = *parts.get(4).unwrap_or(&"");
            branches.push(GitBranchInfo {
                name: full_ref.to_owned(),
                short_name: short_name.to_owned(),
                remote,
                current: false,
                head: (*parts.get(2).unwrap_or(&"")).to_owned(),
                upstream: parts
                    .get(3)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                ahead: parse_track_number(track, "ahead "),
                behind: parse_track_number(track, "behind "),
                worktree_id: None,
                last_commit_at: parts
                    .get(5)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
        }
    }

    let base_branch = ["main", "master", "develop"]
        .into_iter()
        .find(|b| local_branches.contains(*b))
        .map(str::to_owned)
        .or_else(|| local_branches.iter().next().cloned());

    let parsed_wts = if wt_res.ok {
        parse_worktree_list(&wt_res.stdout)
    } else {
        vec![ParsedWorktree {
            path: root.to_path_buf(),
            head: String::new(),
            branch: None,
            detached: false,
            bare: false,
            locked: false,
            prunable: false,
        }]
    };

    let active_wts: Vec<(usize, ParsedWorktree)> = parsed_wts
        .into_iter()
        .filter(|w| !w.bare)
        .enumerate()
        .collect();
    let inspect_one_wt = |index: usize, wt: &ParsedWorktree| -> (GitWorktreeInfo, Vec<GitWorkingFile>) {
        let id = worktree_id_for_path(project_id, &wt.path);
        let exists = wt.path.exists();
        let wt_s = wt.path.to_string_lossy();
        let mut st = ParsedStatus {
            branch: wt.branch.clone(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            dirty_files: Vec::new(),
            unmerged_files: Vec::new(),
            items: Vec::new(),
        };
        let mut base_changed_files = Vec::new();
        if exists {
            let st_res = run_git_safe(
                &["-C", &wt_s, "-c", "core.quotepath=false", "status", "--porcelain=v1", "-b", "-uall"],
                Some(&wt.path),
            );
            if st_res.ok {
                st = parse_porcelain_status(&st_res.stdout);
                if st.items.len() > 500 {
                    st.items.truncate(500);
                }
                if st.dirty_files.len() > 500 {
                    st.dirty_files.truncate(500);
                }
            }
            let effective_branch = st.branch.clone().or_else(|| wt.branch.clone());
            if let (Some(ref base), Some(ref cur)) = (&base_branch, &effective_branch) {
                if cur != base && !base.starts_with('-') {
                    let spec = format!("{base}...HEAD");
                    let diff_res = run_git_safe(
                        &["-C", &wt_s, "-c", "core.quotepath=false", "diff", "--name-only", &spec, "--"],
                        Some(&wt.path),
                    );
                    if diff_res.ok {
                        base_changed_files = diff_res
                            .stdout
                            .lines()
                            .filter(|l| !l.is_empty())
                            .take(200)
                            .map(str::to_owned)
                            .collect();
                    }
                }
            }
        }
        let items = st.items;
        let info = GitWorktreeInfo {
            id,
            path: wt.path.to_string_lossy().to_string(),
            name: wt
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("worktree")
                .to_owned(),
            branch: st.branch.or_else(|| wt.branch.clone()),
            head: wt.head.clone(),
            detached: wt.detached,
            is_main: index == 0,
            locked: wt.locked,
            prunable: wt.prunable || !exists,
            dirty_files: st.dirty_files,
            staged_count: st.staged_count,
            unstaged_count: st.unstaged_count,
            untracked_count: st.untracked_count,
            unmerged_files: st.unmerged_files,
            ahead: st.ahead,
            behind: st.behind,
            base_changed_files,
        };
        (info, items)
    };
    let mut worktrees = Vec::with_capacity(active_wts.len());
    let mut items_by_wt: HashMap<String, Vec<GitWorkingFile>> = HashMap::with_capacity(active_wts.len());
    if active_wts.len() >= 2 {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cursor = AtomicUsize::new(0);
        let slots: Vec<std::sync::Mutex<Option<(GitWorktreeInfo, Vec<GitWorkingFile>)>>> =
            (0..active_wts.len()).map(|_| std::sync::Mutex::new(None)).collect();
        let workers = active_wts.len().min(4);
        std::thread::scope(|s| {
            for _ in 0..workers {
                let cursor = &cursor;
                let slots = &slots;
                let active_wts = &active_wts;
                let inspect_one_wt = &inspect_one_wt;
                s.spawn(move || loop {
                    let pos = cursor.fetch_add(1, Ordering::Relaxed);
                    if pos >= active_wts.len() {
                        break;
                    }
                    let (idx, ref wt) = active_wts[pos];
                    let res = inspect_one_wt(idx, wt);
                    if let Ok(mut guard) = slots[pos].lock() {
                        *guard = Some(res);
                    }
                });
            }
        });
        for slot in slots {
            if let Some((info, items)) = slot.into_inner().ok().flatten() {
                items_by_wt.insert(info.id.clone(), items);
                worktrees.push(info);
            }
        }
    } else {
        for (index, wt) in &active_wts {
            let (info, items) = inspect_one_wt(*index, wt);
            items_by_wt.insert(info.id.clone(), items);
            worktrees.push(info);
        }
    }

    let root_norm = normalize_path(root);
    let active_wt_idx = opts
        .worktree_id
        .as_deref()
        .and_then(|id| worktrees.iter().position(|w| w.id == id))
        .or_else(|| worktrees.iter().position(|w| normalize_raw_path(&w.path) == root_norm))
        .or_else(|| (!worktrees.is_empty()).then_some(0));

    let active_wt_id = active_wt_idx.map(|i| worktrees[i].id.clone());
    let active_wt_branch = active_wt_idx.and_then(|i| worktrees[i].branch.clone());
    let active_wt_path = active_wt_idx
        .map(|i| PathBuf::from(&worktrees[i].path))
        .unwrap_or_else(|| root.to_path_buf());

    for br in &mut branches {
        if !br.remote {
            br.worktree_id = worktrees
                .iter()
                .find(|w| w.branch.as_deref() == Some(br.short_name.as_str()))
                .map(|w| w.id.clone());
            br.current = active_wt_branch.as_deref() == Some(br.short_name.as_str());
        }
    }

    let mut changes = active_wt_id
        .as_deref()
        .and_then(|id| items_by_wt.remove(id))
        .unwrap_or_default();
    if !changes.is_empty() && active_wt_path.is_dir() {
        let wt_s = active_wt_path.to_string_lossy().into_owned();
        let (u_stat, s_stat) = std::thread::scope(|s| {
            let wt_ref = active_wt_path.as_path();
            let wt_s_ref = wt_s.as_str();
            let h_u = s.spawn(move || {
                run_git_safe(
                    &["-C", wt_s_ref, "-c", "core.quotepath=false", "diff", "--numstat"],
                    Some(wt_ref),
                )
            });
            let s_stat = run_git_safe(
                &["-C", wt_s_ref, "-c", "core.quotepath=false", "diff", "--cached", "--numstat"],
                Some(wt_ref),
            );
            let u_stat = h_u.join().unwrap_or_else(|_| {
                run_git_safe(
                    &["-C", wt_s_ref, "-c", "core.quotepath=false", "diff", "--numstat"],
                    Some(wt_ref),
                )
            });
            (u_stat, s_stat)
        });
        let mut stats: HashMap<String, (usize, usize)> = HashMap::new();
        for res in [u_stat, s_stat] {
            if !res.ok {
                continue;
            }
            for line in res.stdout.lines() {
                let mut cols = line.splitn(3, '\t');
                let (Some(a), Some(r), Some(p)) = (cols.next(), cols.next(), cols.next()) else {
                    continue;
                };
                let entry = stats.entry(p.to_owned()).or_insert((0, 0));
                entry.0 += a.parse::<usize>().unwrap_or(0);
                entry.1 += r.parse::<usize>().unwrap_or(0);
            }
        }
        let mut untracked_counted = 0usize;
        for item in &mut changes {
            if let Some((a, r)) = stats.get(&item.path) {
                item.added = *a;
                item.removed = *r;
            } else if item.status == "untracked" && untracked_counted < 80 {
                untracked_counted += 1;
                if let Ok(abs) = safe_resolve_inside(&active_wt_path, &item.path, false) {
                    if let Ok(meta) = fs::metadata(&abs) {
                        if meta.len() <= MAX_DIFF_BYTES as u64 {
                            if let Ok(bytes) = fs::read(&abs) {
                                if !bytes.contains(&0) {
                                    let count = bytes.iter().filter(|&&b| b == b'\n').count()
                                        + usize::from(!bytes.is_empty() && *bytes.last().unwrap_or(&b'\n') != b'\n');
                                    item.added = count;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let conflicts = detect_worktree_conflicts(&worktrees, base_branch.as_deref());

    let mut tags = Vec::new();
    if tag_res.ok {
        for line in tag_res.stdout.lines().take(60) {
            if line.trim().is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\x1f').collect();
            let name = *parts.first().unwrap_or(&"");
            if name.is_empty() {
                continue;
            }
            tags.push(GitTagInfo {
                name: name.to_owned(),
                head: (*parts.get(1).unwrap_or(&"")).to_owned(),
                date: parts.get(2).filter(|s| !s.is_empty()).map(|s| (*s).to_owned()),
            });
        }
    }

    let mut stashes = Vec::new();
    if stash_res.ok {
        for line in stash_res.stdout.lines().take(40) {
            if line.trim().is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\x1f').collect();
            let r = *parts.first().unwrap_or(&"stash@{0}");
            let msg = *parts.get(1).unwrap_or(&"");
            let date = parts.get(2).filter(|s| !s.is_empty()).map(|s| (*s).to_owned());
            let (branch, clean_msg) = msg
                .strip_prefix("WIP on ")
                .or_else(|| msg.strip_prefix("On "))
                .and_then(|rest| rest.split_once(':'))
                .map(|(b, m)| (Some(b.trim().to_owned()), m.trim().to_owned()))
                .unwrap_or((None, msg.to_owned()));
            stashes.push(GitStashInfo {
                r#ref: r.to_owned(),
                message: clean_msg,
                branch,
                date,
            });
        }
    }

    let limit = opts.limit.unwrap_or(120).clamp(20, 300);
    let max_flag = format!("--max-count={limit}");
    let active_s = active_wt_path.to_string_lossy().to_string();
    let mut log_args = vec![
        "-C",
        active_s.as_str(),
        "log",
        "--date-order",
        max_flag.as_str(),
        "--format=%H\x1f%h\x1f%P\x1f%an\x1f%ae\x1f%aI\x1f%s\x1f%D\x1e",
    ];
    let branch_owned = opts
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .map(str::to_owned);
    if let Some(ref b) = branch_owned {
        log_args.push(b.as_str());
    } else {
        log_args.push("--all");
    }
    let query_trimmed = opts.query.as_deref().map(str::trim).unwrap_or("");
    let is_hash_query = (4..=40).contains(&query_trimmed.len())
        && query_trimmed.bytes().all(|b| b.is_ascii_hexdigit());
    let grep_flag = (!query_trimmed.is_empty() && !is_hash_query).then(|| format!("--grep={query_trimmed}"));
    if let Some(ref gf) = grep_flag {
        log_args.push("--fixed-strings");
        log_args.push(gf.as_str());
    }

    let log_res = run_git_safe(&log_args, Some(&active_wt_path));
    let mut wt_heads: HashMap<&str, Vec<&str>> = HashMap::new();
    for wt in &worktrees {
        if !wt.head.is_empty() {
            wt_heads.entry(wt.head.as_str()).or_default().push(wt.name.as_str());
        }
    }
    let mut raw_commits = Vec::new();
    let q_lower = query_trimmed.to_ascii_lowercase();
    if log_res.ok {
        for chunk in log_res.stdout.split('\x1e') {
            let cleaned = chunk.trim_start();
            if cleaned.is_empty() {
                continue;
            }
            let parts: Vec<&str> = cleaned.split('\x1f').collect();
            let hash = *parts.first().unwrap_or(&"");
            if hash.is_empty() {
                continue;
            }
            let subject = *parts.get(6).unwrap_or(&"");
            if is_hash_query
                && !hash.to_ascii_lowercase().starts_with(&q_lower)
                && !subject.to_ascii_lowercase().contains(&q_lower)
            {
                continue;
            }
            let mut refs = parse_refs_decoration(*parts.get(7).unwrap_or(&""));
            if let Some(wt_names) = wt_heads.get(hash) {
                for wn in wt_names {
                    refs.push(GitCommitRefBadge {
                        kind: "worktree",
                        label: format!("wt:{wn}"),
                    });
                }
            }
            let short_hash = *parts.get(1).unwrap_or(&"");
            raw_commits.push(RawCommitInput {
                hash: hash.to_owned(),
                short_hash: if short_hash.is_empty() {
                    hash.chars().take(7).collect()
                } else {
                    short_hash.to_owned()
                },
                parents: parts
                    .get(2)
                    .unwrap_or(&"")
                    .split_whitespace()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
                author: (*parts.get(3).unwrap_or(&"")).to_owned(),
                email: (*parts.get(4).unwrap_or(&"")).to_owned(),
                date: (*parts.get(5).unwrap_or(&"")).to_owned(),
                subject: subject.to_owned(),
                refs,
            });
        }
    }
    let commits = layout_commit_graph(raw_commits);

    GitState {
        is_git: true,
        project_id: project_id.to_owned(),
        active_worktree_id: active_wt_id,
        base_branch,
        remote_url,
        remote_repo,
        worktrees,
        conflicts,
        branches,
        tags,
        stashes,
        commits,
        changes,
        fetched_at: now_iso(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitFileStat {
    pub path: String,
    pub status: &'static str,
    pub added: usize,
    pub removed: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitDetail {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub subject: String,
    pub body: String,
    pub refs: Vec<String>,
    pub files: Vec<CommitFileStat>,
    pub diff: String,
    pub truncated: bool,
}

pub fn inspect_git_commit(root: &Path, hash: &str) -> Result<GitCommitDetail, String> {
    if !valid_git_hash(hash) {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    let root_s = root.to_string_lossy();
    let meta = run_git_safe(
        &[
            "-C",
            &root_s,
            "show",
            "-s",
            "--format=%H\x1f%h\x1f%P\x1f%an\x1f%aI\x1f%s\x1f%D\x1f%b",
            hash,
        ],
        Some(root),
    );
    if !meta.ok || meta.stdout.trim().is_empty() {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    let parts: Vec<&str> = meta.stdout.splitn(8, '\x1f').collect();
    let full_hash = (*parts.first().unwrap_or(&hash)).to_owned();
    let short_raw = *parts.get(1).unwrap_or(&"");
    let num = run_git_safe(
        &["-C", &root_s, "-c", "core.quotepath=false", "show", "-m", "--first-parent", "--numstat", "--format=", hash],
        Some(root),
    );
    let mut files = Vec::new();
    if num.ok {
        for line in num.stdout.lines() {
            let mut cols = line.splitn(3, '\t');
            let (Some(a), Some(r), Some(p)) = (cols.next(), cols.next(), cols.next()) else {
                continue;
            };
            files.push(CommitFileStat {
                path: p.to_owned(),
                status: "edit",
                added: a.parse().unwrap_or(0),
                removed: r.parse().unwrap_or(0),
            });
        }
    }
    let show = run_git_safe(
        &["-C", &root_s, "-c", "core.quotepath=false", "show", "-m", "--first-parent", "--format=", "--unified=3", hash],
        Some(root),
    );
    let raw_diff = if show.ok { show.stdout } else { String::new() };
    let truncated = raw_diff.len() > MAX_DIFF_BYTES;
    let diff = if truncated {
        raw_diff.chars().take(MAX_DIFF_BYTES).collect()
    } else {
        raw_diff
    };

    Ok(GitCommitDetail {
        short_hash: if short_raw.is_empty() {
            full_hash.chars().take(7).collect()
        } else {
            short_raw.to_owned()
        },
        hash: full_hash,
        parents: parts
            .get(2)
            .unwrap_or(&"")
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        author: (*parts.get(3).unwrap_or(&"")).to_owned(),
        date: (*parts.get(4).unwrap_or(&"")).to_owned(),
        subject: (*parts.get(5).unwrap_or(&"")).to_owned(),
        refs: parts
            .get(6)
            .unwrap_or(&"")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        body: parts.get(7).unwrap_or(&"").trim().to_owned(),
        files,
        diff,
        truncated,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileDiff {
    pub path: String,
    pub diff: String,
    pub truncated: bool,
}

pub fn inspect_git_file_diff(root: &Path, file_path: &str, staged: bool) -> Result<GitFileDiff, String> {
    inspect_git_file_diff_at(root, file_path, staged, None)
}

pub fn inspect_git_file_diff_at(
    root: &Path,
    file_path: &str,
    staged: bool,
    commit: Option<&str>,
) -> Result<GitFileDiff, String> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() || trimmed.contains("..") || Path::new(trimmed).is_absolute() || is_sensitive_path(trimmed) {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let root_s = root.to_string_lossy();
    if let Some(commit_hash) = commit.map(str::trim).filter(|s| !s.is_empty()) {
        if !valid_git_hash(commit_hash) {
            return Err("PROJECT_GIT_FAILED".to_owned());
        }
        let show = run_git_safe(
            &[
                "-C",
                root_s.as_ref(),
                "-c",
                "core.quotepath=false",
                "show",
                "-m",
                "--first-parent",
                "--format=",
                "--unified=3",
                commit_hash,
                "--",
                trimmed,
            ],
            Some(root),
        );
        let raw_commit = if show.ok { show.stdout } else { String::new() };
        let truncated_commit = raw_commit.len() > MAX_DIFF_BYTES;
        let diff_commit = if truncated_commit {
            raw_commit.chars().take(MAX_DIFF_BYTES).collect()
        } else {
            raw_commit
        };
        return Ok(GitFileDiff {
            path: trimmed.to_owned(),
            diff: diff_commit,
            truncated: truncated_commit,
        });
    }
    let mut args = vec!["-C", root_s.as_ref(), "-c", "core.quotepath=false", "diff", "--unified=3"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(trimmed);
    let res = run_git_safe(&args, Some(root));
    let mut raw = if res.ok { res.stdout } else { String::new() };
    let mut untracked_truncated = false;
    if raw.trim().is_empty() && !staged {
        if let Ok(abs) = safe_resolve_inside(root, trimmed, false) {
            if let Ok(meta) = fs::metadata(&abs) {
                let file_len = meta.len() as usize;
                let read_cap = MAX_DIFF_BYTES;
                if let Ok(mut file) = File::open(&abs) {
                    let mut buf = Vec::with_capacity(file_len.min(read_cap));
                    if file.by_ref().take(read_cap as u64).read_to_end(&mut buf).is_ok() && !buf.contains(&0) {
                        let text = String::from_utf8_lossy(&buf);
                        let all_lines: Vec<&str> = text.lines().collect();
                        let max_lines = 2000usize;
                        untracked_truncated = file_len > read_cap || all_lines.len() > max_lines;
                        let shown: Vec<String> = all_lines.into_iter().take(max_lines).map(|l| format!("+{l}")).collect();
                        raw = format!(
                            "diff --git a/{trimmed} b/{trimmed}\nnew file mode 100644\n--- /dev/null\n+++ b/{trimmed}\n@@ -0,0 +1,{} @@\n{}",
                            shown.len(),
                            shown.join("\n")
                        );
                    }
                }
            }
        }
    }
    let truncated = untracked_truncated || raw.len() > MAX_DIFF_BYTES;
    let diff = if raw.len() > MAX_DIFF_BYTES {
        raw.chars().take(MAX_DIFF_BYTES).collect()
    } else {
        raw
    };
    Ok(GitFileDiff {
        path: trimmed.to_owned(),
        diff,
        truncated,
    })
}

/// Collects commits per worktree with full commit message bodies (`%B`) so
/// `Helm-Session:` / `Session-Key:` trailers and feature-branch ownership stay accurate.
/// Non-main worktrees are inspected first (using `base..HEAD` when distinct from base) so
/// feature-branch commits are attributed to their own worktree before main claims shared history.
pub fn collect_worktree_commits_for_attribution(
    worktrees: &[GitWorktreeInfo],
    base_branch: Option<&str>,
    max_per_worktree: usize,
) -> Vec<CommitAttributionInput> {
    let limit = max_per_worktree.clamp(10, 120);
    let max_flag = format!("--max-count={limit}");
    let mut seen_shas: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = Vec::new();

    // Non-main worktrees first, then main worktrees.
    let ordered = worktrees
        .iter()
        .filter(|w| !w.is_main)
        .chain(worktrees.iter().filter(|w| w.is_main));

    for wt in ordered {
        let wt_path = Path::new(&wt.path);
        if !wt_path.is_dir() {
            continue;
        }
        let wt_branch = wt.branch.clone().unwrap_or_default();
        let range_arg = if !wt.is_main {
            base_branch
                .map(str::trim)
                .filter(|b| !b.is_empty() && *b != wt_branch.as_str() && !b.starts_with('-'))
                .map(|b| format!("{b}..HEAD"))
        } else {
            None
        };

        let run_log = |rev: &str| {
            run_git_safe(
                &[
                    "-C",
                    &wt.path,
                    "log",
                    max_flag.as_str(),
                    "--format=%H\x1f%at\x1f%B\x1e",
                    rev,
                ],
                Some(wt_path),
            )
        };

        let mut res = match range_arg.as_deref() {
            Some(range) => run_log(range),
            None => run_log("HEAD"),
        };
        // Only fall back to HEAD if the `base..HEAD` command itself failed (e.g., missing base ref);
        // an empty stdout with exit code 0 means 0 commits ahead of base and must NOT steal base commits.
        if !res.ok && range_arg.is_some() {
            res = run_log("HEAD");
        }
        if !res.ok {
            continue;
        }

        for chunk in res.stdout.split('\x1e') {
            let cleaned = chunk.trim_start();
            if cleaned.is_empty() {
                continue;
            }
            let mut parts = cleaned.splitn(3, '\x1f');
            let sha = parts.next().unwrap_or("").trim();
            if sha.is_empty() || !seen_shas.insert(sha.to_owned()) {
                continue;
            }
            let ts_secs = parts
                .next()
                .unwrap_or("0")
                .trim()
                .parse::<i64>()
                .unwrap_or(0);
            let body = parts.next().unwrap_or("").trim().to_owned();
            out.push(CommitAttributionInput {
                sha: sha.to_owned(),
                branch: wt_branch.clone(),
                worktree_id: wt.id.clone(),
                worktree_path: wt.path.clone(),
                timestamp_ms: ts_secs.saturating_mul(1000),
                body,
            });
        }
    }

    out
}

pub fn git_fetch(root: &Path) -> Result<String, String> {
    let root_s = root.to_string_lossy();
    let res = run_git_safe(&["-C", &root_s, "fetch", "--all", "--prune"], Some(root));
    if !res.ok {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    let msg = if !res.stderr.trim().is_empty() {
        res.stderr.trim().to_owned()
    } else if !res.stdout.trim().is_empty() {
        res.stdout.trim().to_owned()
    } else {
        "已完成远程同步".to_owned()
    };
    Ok(msg)
}
