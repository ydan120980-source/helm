//! Pure domain logic for discovering, deduplicating, and grouping local project roots
//! across manually added folders, inventory roots, and observed coding sessions.

use crate::git_fast::{git_common_dir, git_common_dir_fast, git_config_remote_repos};
use crate::paths::normalize_path;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Candidate {
    pub dir: PathBuf,
    pub manual: bool,
    pub session: bool,
    pub latest_session_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProjectGroup {
    pub key: String,
    pub common_dir: Option<String>,
    pub dirs: Vec<Candidate>,
    pub alias_paths: Vec<String>,
    pub manual: bool,
    pub session: bool,
    pub latest_session_at: Option<String>,
}

/// If `dir` is a renamed/moved historical workspace path (missing on disk or left as a non-Git shell)
/// whose parent directory contains a unique sibling Git repository whose `.git/config` remote URL
/// matches `dir`'s old folder name (e.g. `token` renamed to `helm` with `legacy-token = .../token.git`),
/// returns that canonical sibling Git repository root and the matched legacy root path.
pub fn resolve_renamed_repo_root(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    if !dir.is_absolute() {
        return None;
    }
    if dir.is_dir() && git_common_dir_fast(dir).1.is_some() {
        return None;
    }

    // Walk up at most 5 levels to find the non-Git/missing folder directly under an existing parent.
    let mut probe = dir.to_path_buf();
    let mut legacy_root: Option<PathBuf> = None;
    for _ in 0..6 {
        let Some(parent) = probe.parent() else {
            break;
        };
        if parent.is_dir() {
            // If `probe` itself is inside another active Git repo, don't remap it.
            if probe.is_dir() && git_common_dir_fast(&probe).1.is_some() {
                return None;
            }
            // Prefer the folder whose direct parent is NOT inside a git repo and holds sibling projects.
            let parent_has_git = git_common_dir_fast(parent).1.is_some();
            if !parent_has_git {
                legacy_root = Some(probe.clone());
                // If probe doesn't exist yet and parent is e.g. `.claude/worktrees`, keep walking if parent looks internal.
                let parent_name = parent.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if matches!(parent_name.to_ascii_lowercase().as_str(), "worktrees" | ".claude" | "src" | "crates") {
                    probe = parent.to_path_buf();
                    continue;
                }
                break;
            }
        }
        probe = parent.to_path_buf();
    }
    let old_root = legacy_root?;
    let parent = old_root.parent()?;
    let old_name = old_root.file_name()?.to_str()?.trim();
    if old_name.is_empty() || old_name.starts_with('.') {
        return None;
    }
    let old_norm = normalize_path(&old_root);

    let entries = fs::read_dir(parent).ok()?;
    let mut matched: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let sib = entry.path();
        if !sib.is_dir() || normalize_path(&sib) == old_norm {
            continue;
        }
        let dot_git = sib.join(".git");
        let config_path = dot_git.join("config");
        if !config_path.is_file() {
            continue;
        }
        let (_, remotes) = git_config_remote_repos(&config_path);
        let remote_matches = remotes.iter().any(|repo| {
            let repo_name = repo.rsplit('/').next().unwrap_or(repo.as_str());
            repo_name.eq_ignore_ascii_case(old_name)
        });
        let wt_matches = if remote_matches {
            false
        } else {
            let wt_dir = dot_git.join("worktrees");
            wt_dir.is_dir()
                && fs::read_dir(&wt_dir)
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|wt| {
                        fs::read_to_string(wt.path().join("gitdir"))
                            .ok()
                            .is_some_and(|raw| {
                                let norm = raw.trim().replace('\\', "/").to_ascii_lowercase();
                                norm.contains(&format!("/{}/", old_name.to_ascii_lowercase()))
                            })
                    })
        };
        if remote_matches || wt_matches {
            matched.push(sib);
            if matched.len() > 1 {
                return None;
            }
        }
    }
    if matched.len() == 1 {
        Some((matched.remove(0), old_root))
    } else {
        None
    }
}

/// Reads saved absolute project root paths from a JSON file (`{ "projects": [...] }`).
pub fn read_saved_roots(file: &Path) -> Vec<PathBuf> {
    let Ok(text) = fs::read_to_string(file) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    parsed["projects"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default()
}

/// Returns the canonical provenance label for a project group.
pub fn project_source_label(manual: bool, session: bool) -> &'static str {
    match (manual, session) {
        (true, true) => "both",
        (true, false) => "manual",
        (false, _) => "session",
    }
}

/// Deduplicates candidate directories and groups sibling Git worktrees under a shared
/// `git:{common_dir}` key, returning deterministically ordered project groups.
pub fn group_project_candidates(
    manual: Vec<PathBuf>,
    inventory_roots: Vec<PathBuf>,
    session_entries: Vec<(String, String)>,
) -> Vec<ProjectGroup> {
    let mut candidates: HashMap<String, Candidate> = HashMap::new();
    let mut alias_by_norm: HashMap<String, Vec<String>> = HashMap::new();
    let mut rename_cache: HashMap<String, Option<(PathBuf, PathBuf)>> = HashMap::new();
    let mut register_dir = |dir: PathBuf, is_manual: bool, session_at: Option<String>| {
        if !dir.is_absolute() {
            return;
        }
        let mut target_dir = dir.clone();
        let mut extra_aliases: Vec<PathBuf> = Vec::new();
        if !is_manual {
            let raw_key = dir.to_string_lossy().to_ascii_lowercase();
            let resolved = rename_cache
                .entry(raw_key)
                .or_insert_with(|| resolve_renamed_repo_root(&dir))
                .clone();
            if let Some((canonical, old_root)) = resolved {
                extra_aliases.push(old_root);
                if normalize_path(&dir) != normalize_path(&extra_aliases[0]) {
                    extra_aliases.push(dir.clone());
                }
                target_dir = canonical;
            }
        }
        if !target_dir.is_dir() {
            return;
        }
        let norm = normalize_path(&target_dir);
        if !extra_aliases.is_empty() {
            let list = alias_by_norm.entry(norm.clone()).or_default();
            for alias in extra_aliases {
                let alias_norm = normalize_path(&alias);
                if alias_norm != norm
                    && !list
                        .iter()
                        .any(|existing| crate::paths::normalize_raw_path(existing) == alias_norm)
                {
                    list.push(alias.to_string_lossy().to_string());
                }
            }
        }
        candidates
            .entry(norm)
            .and_modify(|c| {
                if is_manual {
                    c.manual = true;
                } else {
                    c.session = true;
                }
                if let Some(ref ts) = session_at {
                    if c.latest_session_at.as_ref().is_none_or(|prev| ts > prev) {
                        c.latest_session_at = Some(ts.clone());
                    }
                }
            })
            .or_insert(Candidate {
                dir: target_dir,
                manual: is_manual,
                session: !is_manual,
                latest_session_at: session_at,
            });
    };

    for dir in manual {
        register_dir(dir, true, None);
    }
    for dir in inventory_roots {
        register_dir(dir, true, None);
    }
    for (cwd, end) in session_entries {
        register_dir(PathBuf::from(cwd), false, Some(end));
    }

    let mut sorted_candidates: Vec<(String, Candidate)> = candidates.into_iter().collect();
    sorted_candidates.sort_by(|a, b| {
        b.1.manual
            .cmp(&a.1.manual)
            .then_with(|| b.1.latest_session_at.cmp(&a.1.latest_session_at))
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut groups: HashMap<String, ProjectGroup> = HashMap::new();
    for (norm, item) in sorted_candidates {
        let common_dir = git_common_dir(&item.dir);
        let group_key = if let Some(ref cd) = common_dir {
            format!("git:{cd}")
        } else {
            format!("dir:{norm}")
        };
        let entry = groups.entry(group_key.clone()).or_insert(ProjectGroup {
            key: group_key,
            common_dir,
            dirs: Vec::new(),
            alias_paths: Vec::new(),
            manual: false,
            session: false,
            latest_session_at: None,
        });
        if let Some(aliases) = alias_by_norm.get(&norm) {
            for alias in aliases {
                let alias_norm = crate::paths::normalize_raw_path(alias);
                if !entry
                    .alias_paths
                    .iter()
                    .any(|p| crate::paths::normalize_raw_path(p) == alias_norm)
                {
                    entry.alias_paths.push(alias.clone());
                }
            }
        }
        if item.manual {
            entry.manual = true;
        }
        if item.session {
            entry.session = true;
        }
        if let Some(ref ts) = item.latest_session_at {
            if entry.latest_session_at.as_ref().is_none_or(|prev| ts > prev) {
                entry.latest_session_at = Some(ts.clone());
            }
        }
        entry.dirs.push(item);
    }

    let mut sorted_groups: Vec<ProjectGroup> = groups.into_values().collect();
    sorted_groups.sort_by(|a, b| {
        b.manual
            .cmp(&a.manual)
            .then_with(|| b.latest_session_at.cmp(&a.latest_session_at))
            .then_with(|| a.key.cmp(&b.key))
    });
    for group in &mut sorted_groups {
        group.dirs.sort_by(|a, b| {
            b.manual
                .cmp(&a.manual)
                .then_with(|| a.dir.as_os_str().len().cmp(&b.dir.as_os_str().len()))
                .then_with(|| a.dir.cmp(&b.dir))
        });
    }
    sorted_groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_manual_and_session_dirs_and_tracks_latest_timestamp() {
        let tmp = tempfile::tempdir().unwrap();
        let dir_a = tmp.path().join("alpha");
        let dir_b = tmp.path().join("beta");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        let groups = group_project_candidates(
            vec![dir_a.clone()],
            vec![],
            vec![
                (dir_a.to_string_lossy().to_string(), "2026-11-01T10:00:00Z".to_owned()),
                (dir_a.to_string_lossy().to_string(), "2026-11-02T12:00:00Z".to_owned()),
                (dir_b.to_string_lossy().to_string(), "2026-11-03T08:00:00Z".to_owned()),
            ],
        );

        assert_eq!(groups.len(), 2);
        // Manual projects rank ahead of session-only projects.
        assert!(groups[0].manual && groups[0].session);
        assert_eq!(project_source_label(groups[0].manual, groups[0].session), "both");
        assert_eq!(groups[0].latest_session_at.as_deref(), Some("2026-11-02T12:00:00Z"));
        assert_eq!(project_source_label(groups[1].manual, groups[1].session), "session");
    }

    #[test]
    fn read_saved_roots_filters_relative_and_missing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("projects.json");
        let abs = tmp.path().join("demo");
        fs::write(
            &file,
            serde_json::json!({ "projects": [abs.to_string_lossy(), "relative/path"] }).to_string(),
        )
        .unwrap();
        let loaded = read_saved_roots(&file);
        assert_eq!(loaded, vec![abs]);
        assert!(read_saved_roots(&tmp.path().join("missing.json")).is_empty());
    }

    #[test]
    fn resolves_renamed_git_repo_and_attaches_legacy_alias_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let old_shell = tmp.path().join("token");
        let new_repo = tmp.path().join("helm");
        fs::create_dir_all(old_shell.join("docs")).unwrap();
        fs::create_dir_all(new_repo.join(".git")).unwrap();
        fs::write(
            new_repo.join(".git").join("config"),
            "[remote \"legacy-token\"]\n\turl = https://github.com/org/token.git\n[remote \"origin\"]\n\turl = https://github.com/org/helm.git\n",
        )
        .unwrap();

        let (resolved, old_root) =
            resolve_renamed_repo_root(&old_shell).expect("should map renamed token dir to helm");
        assert_eq!(normalize_path(&resolved), normalize_path(&new_repo));
        assert_eq!(normalize_path(&old_root), normalize_path(&old_shell));

        let groups = group_project_candidates(
            vec![],
            vec![],
            vec![(
                old_shell.to_string_lossy().to_string(),
                "2026-12-02T12:00:00Z".to_owned(),
            )],
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(normalize_path(&groups[0].dirs[0].dir), normalize_path(&new_repo));
        assert!(groups[0]
            .alias_paths
            .iter()
            .any(|p| crate::paths::normalize_raw_path(p) == normalize_path(&old_shell)));
    }
}
