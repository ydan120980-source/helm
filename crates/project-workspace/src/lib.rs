//! Project workspace inspection, Git/worktree orchestration, and GitHub CLI queries.
//!
//! Organized into focused submodules with a strict acyclic dependency order:
//! `paths` -> `git_fast` / `overview` / `storage` / `worktree` / `github` -> `git`.

mod discovery;
mod git;
mod git_fast;
mod github;
mod open_with;
mod overview;
mod paths;
mod storage;
mod worktree;

pub use discovery::{
    group_project_candidates, project_source_label, read_saved_roots, resolve_renamed_repo_root,
    Candidate, ProjectGroup,
};
pub use git::{
    git_fetch, inspect_git_commit, inspect_git_file_diff, inspect_git_file_diff_at,
    inspect_project_git, layout_commit_graph, CommitFileStat, GitBranchInfo, GitCommitDetail,
    GitCommitEdge, GitCommitNode, GitCommitRefBadge, GitFileDiff, GitInspectOptions, GitStashInfo,
    GitState, GitTagInfo, RawCommitInput,
};
pub use git_fast::{
    fast_git_summary, fast_worktree_branch, git_common_dir, git_common_dir_fast,
    git_config_remote_repos, FastGitSummary,
};
pub use github::{create_github_pr, inspect_project_github, CreatePrRequest, GithubInspectOptions};
pub use open_with::{detect_open_with_apps, launch_open_with, OpenWithApp};
pub use overview::{
    inspect_project_overview, read_project_doc, read_project_file, read_project_image,
    DetectedResultRef, LanguageStat, ProjectDirNode, ProjectDocContent, ProjectDocEntry,
    ProjectImageData, ProjectOverview, ProjectStackItem, ProjectTestSuite,
};
pub use paths::{
    is_safe_openable_url, is_sensitive_name, is_sensitive_path, normalize_path, normalize_raw_path,
    parse_git_remote_repo, project_id_for_key, safe_resolve_inside, worktree_id_for_path,
};
pub use storage::{
    clean_artifact_target, detect_artifact_in_use, display_path, inspect_projects_storage,
    inspect_projects_storage_with_caches, inspect_shared_caches, summarize_clean_results,
    ArtifactCategory, ArtifactEntry, CleanArtifactItemResult, CleanItemStatus, SharedCacheInfo,
    SharedCacheStatus, StorageCleanResult, StorageProjectInput, StorageScanResult,
    StorageWorktreeGroup, StorageWorktreeInput,
};
pub use worktree::{
    create_worktree, detect_worktree_conflicts, remove_worktree, GitWorkingFile,
    GitWorktreeConflict, GitWorktreeInfo, WorktreeCreateRequest,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git command should run");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn remote_and_url_validation() {
        assert_eq!(
            parse_git_remote_repo("https://github.com/ydan120980-source/helm.git").as_deref(),
            Some("ydan120980-source/helm")
        );
        assert_eq!(
            parse_git_remote_repo("git@github.com:pingdotgg/t3code.git").as_deref(),
            Some("pingdotgg/t3code")
        );
        assert_eq!(parse_git_remote_repo("https://gitlab.com/a/b.git"), None);
        assert!(is_safe_openable_url("https://github.com/a/b/pull/1").is_some());
        assert!(is_safe_openable_url("https://user:pass@github.com/a/b").is_none());
        assert!(is_safe_openable_url("https://evil.example/a/b").is_none());
    }

    #[test]
    fn overview_docs_git_and_worktree_conflicts_work() {
        let tmp = tempfile::tempdir().unwrap();
        let main_repo = tmp.path().join("demo");
        let wt_feature = tmp.path().join("demo-wt");
        let outside = tmp.path().join("outside.md");
        fs::write(&outside, "# secret").unwrap();
        fs::create_dir_all(main_repo.join("src")).unwrap();
        fs::create_dir_all(main_repo.join("docs")).unwrap();

        let status = Command::new("git")
            .args(["init", "-b", "main"])
            .arg(&main_repo)
            .status()
            .unwrap();
        assert!(status.success());
        git(&main_repo, &["config", "user.name", "Test User"]);
        git(&main_repo, &["config", "user.email", "test@example.com"]);
        git(&main_repo, &["remote", "add", "origin", "https://github.com/org/demo.git"]);

        fs::write(
            main_repo.join("package.json"),
            r#"{"name":"demo","description":"Demo","scripts":{"test":"node --test"},"dependencies":{"react":"^19.0.0"},"devDependencies":{"tailwindcss":"^4.0.0"}}"#,
        )
        .unwrap();
        fs::write(main_repo.join("README.md"), "# Demo\n\nHi").unwrap();
        fs::write(main_repo.join("REVIEW.md"), "# Review Standards\n").unwrap();
        fs::write(main_repo.join("docs/PLAN.md"), "# Plan").unwrap();
        fs::write(main_repo.join("src/index.ts"), "export const x = 1;\n").unwrap();
        fs::write(main_repo.join(".env"), "SECRET=1").unwrap();

        git(&main_repo, &["add", "package.json", "README.md", "REVIEW.md", "docs/PLAN.md", "src/index.ts"]);
        git(&main_repo, &["commit", "-m", "init"]);

        let wt_s = wt_feature.to_string_lossy().to_string();
        git(&main_repo, &["worktree", "add", "-b", "codex/wt1", &wt_s, "main"]);

        // Overlapping edits in both worktrees on src/index.ts
        fs::write(main_repo.join("src/index.ts"), "export const x = 2;\n").unwrap();
        fs::write(wt_feature.join("src/index.ts"), "export const x = 3;\n").unwrap();

        let overview = inspect_project_overview(&main_repo, "p1").unwrap();
        assert_eq!(overview.name, "demo");
        assert!(overview.stack.iter().any(|s| s.name == "React"));
        assert!(overview.stack.iter().any(|s| s.name == "Tailwind CSS"));
        assert!(overview.plans.iter().any(|d| d.path == "docs/PLAN.md"));
        assert!(overview.plans.iter().any(|d| d.path == "REVIEW.md" && d.category == "guide"));
        assert!(!overview.docs.iter().any(|d| d.name == ".env"));

        let doc = read_project_doc(&main_repo, "README.md").unwrap();
        assert!(doc.content.contains("Demo"));
        assert_eq!(
            read_project_doc(&main_repo, "../outside.md").err().as_deref(),
            Some("PROJECT_PATH_REJECTED")
        );
        assert_eq!(
            read_project_doc(&main_repo, ".env").err().as_deref(),
            Some("PROJECT_PATH_REJECTED")
        );

        let git_state = inspect_project_git(&main_repo, "p1", &GitInspectOptions::default());
        assert!(git_state.is_git);
        assert_eq!(git_state.worktrees.len(), 2);
        assert!(git_state
            .conflicts
            .iter()
            .any(|c| c.kind == "dirty-overlap" && c.files.contains(&"src/index.ts".to_owned())));
        assert!(!git_state.commits.is_empty());

        let detail = inspect_git_commit(&main_repo, &git_state.commits[0].hash).unwrap();
        assert_eq!(detail.subject, "init");

        let diff = inspect_git_file_diff(&main_repo, "src/index.ts", false).unwrap();
        assert!(diff.diff.contains("export const x = 2"));
        assert_eq!(
            inspect_git_file_diff(&main_repo, ".env", false).err().as_deref(),
            Some("PROJECT_PATH_REJECTED")
        );
    }

    #[test]
    fn project_file_image_and_open_with_guards_work() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        let outside_img = tmp.path().join("escape.png");
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();

        let png_stub: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        fs::write(root.join("assets/logo.png"), png_stub).unwrap();
        fs::write(&outside_img, png_stub).unwrap();
        fs::write(root.join("assets/icon.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>").unwrap();
        fs::write(root.join("src/main.ts"), "export const answer = 42;\n").unwrap();
        fs::write(root.join("src/bin.dat"), [0u8, 1, 2, 3, 0, 255]).unwrap();
        fs::write(root.join(".env"), "SECRET=abc\n").unwrap();

        let img = read_project_image(&root, None, "assets/logo.png").unwrap();
        assert_eq!(img.mime, "image/png");
        assert!(img.data_url.starts_with("data:image/png;base64,"));
        let rel_img = read_project_image(&root, Some("docs/README.md"), "../assets/logo.png").unwrap();
        assert_eq!(rel_img.mime, "image/png");
        let svg = read_project_image(&root, None, "assets/icon.svg").unwrap();
        assert_eq!(svg.mime, "image/svg+xml");
        assert!(read_project_image(&root, None, "../escape.png").is_err());
        assert!(read_project_image(&root, None, "src/main.ts").is_err());

        let file = read_project_file(&root, "src/main.ts").unwrap();
        assert!(file.content.contains("answer = 42"));
        assert!(!file.truncated);
        assert_eq!(
            read_project_file(&root, "src/bin.dat").err().as_deref(),
            Some("PROJECT_BINARY_FILE")
        );
        assert_eq!(
            read_project_file(&root, ".env").err().as_deref(),
            Some("PROJECT_PATH_REJECTED")
        );

        let apps = detect_open_with_apps();
        assert!(apps.iter().any(|a| a.id == "explorer" && a.supports_dir && a.supports_file));
        assert!(apps.iter().any(|a| a.id == "system" && a.supports_dir && a.supports_file));
    }
}

