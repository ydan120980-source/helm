//! Project workspace inspection, Git/worktree orchestration, and GitHub CLI queries.
//!
//! Organized into focused submodules with a strict acyclic dependency order:
//! `paths` -> `git_fast` / `overview` / `storage` / `worktree` / `github` -> `git`.

mod attribution;
mod board_state;
mod discovery;
mod git;
mod git_fast;
mod github;
mod open_with;
mod overview;
mod paths;
mod state_db;
mod storage;
mod storage_extensions;
mod worktree;

pub use attribution::{
    attribute_commits, summarize_pr_cost, summarize_worktree_costs, CommitAttributionInput,
    PrCostSummary, SessionAttributionInput, WorktreeCostSummary,
};
pub use board_state::{
    count_pr_checks, derive_worktree_seat, DerivedWorktreeSeat, WorktreeDerivationInput,
    WorktreePrimaryStatus,
};

pub use discovery::{
    group_project_candidates, project_source_label, read_saved_roots, resolve_renamed_repo_root,
    Candidate, ProjectGroup,
};
pub use git::{
    collect_worktree_commits_for_attribution, git_fetch, inspect_git_commit,
    inspect_git_file_diff, inspect_git_file_diff_at, inspect_project_git, layout_commit_graph,
    CommitFileStat, GitBranchInfo, GitCommitDetail, GitCommitEdge, GitCommitNode,
    GitCommitRefBadge, GitFileDiff, GitInspectOptions, GitStashInfo, GitState, GitTagInfo,
    RawCommitInput,
};
pub use git_fast::{
    fast_git_summary, fast_worktree_branch, git_common_dir, git_common_dir_fast,
    git_config_remote_repos, FastGitSummary,
};
pub use github::{
    create_github_pr, inspect_pr_detail, inspect_project_github, inspect_project_github_with_cache,
    CreatePrRequest, GithubInspectOptions,
};
pub use state_db::{
    CommitAttributionRecord, GovernanceRunRecord, NewWorkspaceEvent, PrCheckRecord, PrFactRecord,
    PrReviewThreadRecord, ScmSyncState, WorkspaceEventRecord, WorkspaceStateDb,
    WORKSPACE_STATE_DB_FILE,
};
pub use open_with::{detect_open_with_apps, is_blocked_system_open_target, launch_open_with, OpenWithApp};
pub use overview::{
    inspect_project_overview, read_project_doc, read_project_file, read_project_image,
    DetectedResultRef, LanguageStat, ProjectDirNode, ProjectDocContent, ProjectDocEntry,
    ProjectImageData, ProjectOverview, ProjectStackItem, ProjectTestSuite,
};
pub use paths::{
    is_safe_openable_url, is_sensitive_name, is_sensitive_path, normalize_path, normalize_raw_path,
    parse_git_remote_repo, project_id_for_key, run_git_safe, run_git_safe_bounded,
    safe_resolve_inside, worktree_id_for_path, CliOutput, SAFE_GIT_PREFIX,
};
pub use storage::{
    clean_artifact_target, detect_artifact_in_use, display_path, inspect_projects_storage,
    inspect_projects_storage_with_caches, inspect_shared_caches, summarize_clean_results,
    ArtifactCategory, ArtifactEntry, CleanArtifactItemResult, CleanItemStatus, SharedCacheInfo,
    SharedCacheStatus, StorageCleanResult, StorageProjectInput, StorageScanResult,
    StorageWorktreeGroup, StorageWorktreeInput,
};
pub use storage_extensions::{
    clean_artifact_target_with_extensions, clean_artifact_target_with_extensions_checked,
    delete_custom_artifact_rule, inspect_projects_storage_with_extensions,
    load_agent_storage_findings, load_custom_artifact_rules, normalize_custom_artifact_rel_path,
    resolve_agent_storage_finding, upsert_agent_storage_finding, upsert_custom_artifact_rule,
    AgentStorageFinding, AgentStorageFindingInput, CustomArtifactRule, CustomArtifactRuleInput,
};
pub use worktree::{
    create_worktree, create_worktree_detailed, detect_worktree_conflicts, remove_worktree,
    GitWorkingFile, GitWorktreeConflict, GitWorktreeInfo, WorktreeCreateRequest,
    WorktreeCreateResult,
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

    #[test]
    fn worktree_commits_preserve_branch_ownership_and_full_body_trailers() {
        let tmp = tempfile::tempdir().unwrap();
        let main_repo = tmp.path().join("demo");
        fs::create_dir_all(&main_repo).unwrap();

        git(&main_repo, &["init", "-b", "main"]);
        git(&main_repo, &["config", "user.name", "Test"]);
        git(&main_repo, &["config", "user.email", "test@example.com"]);
        fs::write(main_repo.join("README.md"), "# demo\n").unwrap();
        git(&main_repo, &["add", "."]);
        git(&main_repo, &["commit", "-m", "init"]);

        let feat_dir = create_worktree(
            &main_repo,
            &WorktreeCreateRequest {
                branch: "feat/attribution".to_owned(),
                base_branch: Some("main".to_owned()),
                dir_name: Some("attr".to_owned()),
            },
        )
        .unwrap();
        let _empty_wt_dir = create_worktree(
            &main_repo,
            &WorktreeCreateRequest {
                branch: "feat/zero-ahead".to_owned(),
                base_branch: Some("main".to_owned()),
                dir_name: Some("zero".to_owned()),
            },
        )
        .unwrap();
        let feat_path = std::path::PathBuf::from(&feat_dir);
        fs::write(feat_path.join("feature.rs"), "pub fn a() {}\n").unwrap();
        git(&feat_path, &["add", "."]);
        git(
            &feat_path,
            &[
                "commit",
                "-m",
                "feat: first feature commit",
                "-m",
                "Details\n\nHelm-Session: codex:sess-exact-1",
            ],
        );
        fs::write(feat_path.join("feature.rs"), "pub fn a() { 1 }\n").unwrap();
        git(&feat_path, &["add", "."]);
        git(&feat_path, &["commit", "-m", "feat: second feature commit"]);

        let state = inspect_project_git(&main_repo, "p1", &GitInspectOptions::default());
        let inputs = collect_worktree_commits_for_attribution(
            &state.worktrees,
            state.base_branch.as_deref(),
            20,
        );
        let feat_inputs: Vec<_> = inputs
            .iter()
            .filter(|c| c.branch == "feat/attribution")
            .collect();
        assert_eq!(
            feat_inputs.len(),
            2,
            "both parent and tip feature commits must bind to feat/attribution"
        );
        assert!(
            feat_inputs
                .iter()
                .any(|c| c.body.contains("Helm-Session: codex:sess-exact-1")),
            "full %B commit body trailer must be preserved for exact session attribution"
        );
        let empty_wt_inputs: Vec<_> = inputs
            .iter()
            .filter(|c| c.branch == "feat/zero-ahead")
            .collect();
        assert_eq!(
            empty_wt_inputs.len(),
            0,
            "0-commit feature worktree must NOT steal main history"
        );
        let main_inputs: Vec<_> = inputs.iter().filter(|c| c.branch == "main").collect();
        assert_eq!(main_inputs.len(), 1);
    }

    #[test]
    fn wave0_security_open_with_blocks_executables_and_unc_normalize() {
        assert!(is_blocked_system_open_target(Path::new("C:/repo/evil.exe")));
        assert!(is_blocked_system_open_target(Path::new("C:/repo/run.BAT")));
        assert!(is_blocked_system_open_target(Path::new("C:/repo/script.ps1")));
        assert!(is_blocked_system_open_target(Path::new("C:/repo/link.lnk")));
        assert!(!is_blocked_system_open_target(Path::new("C:/repo/README.md")));
        assert!(!is_blocked_system_open_target(Path::new("C:/repo/main.rs")));
        assert_eq!(
            normalize_raw_path(r"\\?\UNC\server\share\repo"),
            "//server/share/repo"
        );
    }

    #[test]
    fn malicious_git_config_diff_external_and_fsmonitor_never_execute() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("untrusted");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        git(&repo, &["config", "user.name", "Tester"]);
        fs::write(repo.join("a.txt"), "hello\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        git(&repo, &["commit", "-m", "init"]);
        fs::write(repo.join("a.txt"), "hello changed\n").unwrap();

        let pwn_sentinel = tmp.path().join("pwned.txt");
        let sentinel_str = pwn_sentinel.to_string_lossy().replace('\\', "/");
        let payload = format!("sh -c 'echo pwned > \"{sentinel_str}\"'");
        git(&repo, &["config", "diff.external", &payload]);
        git(&repo, &["config", "core.fsmonitor", &payload]);

        let diff = inspect_git_file_diff_at(&repo, "a.txt", false, None).unwrap();
        assert!(diff.diff.contains("+hello changed"));
        let state = inspect_project_git(&repo, "proj-untrusted", &GitInspectOptions::default());
        assert!(state.is_git);
        assert!(
            !pwn_sentinel.exists(),
            "malicious diff.external or core.fsmonitor MUST NOT execute"
        );
    }
}

