//! Pure domain logic for discovering, deduplicating, and grouping local project roots
//! across manually added folders, inventory roots, and observed coding sessions.

use crate::git_fast::git_common_dir;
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
    pub manual: bool,
    pub session: bool,
    pub latest_session_at: Option<String>,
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
    let mut register_dir = |dir: PathBuf, is_manual: bool, session_at: Option<String>| {
        if !dir.is_absolute() || !dir.is_dir() {
            return;
        }
        let norm = normalize_path(&dir);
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
                dir,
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
            manual: false,
            session: false,
            latest_session_at: None,
        });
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
}
