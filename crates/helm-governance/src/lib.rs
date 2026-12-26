//! Helm local deterministic AI engineering governance engine (V1 + V2).
//!
//! Strict acyclic module layering:
//! `models` / `runner` -> `policy` / `cycle_scan` -> `contract` / `doctor` -> `approval` / `budget` / `hooks` -> `adapters` -> `scheduler`.

mod adapters;
mod approval;
mod budget;
mod contract;
mod custom_extensions;
mod cycle_scan;
mod doctor;
mod hooks;
mod models;
mod policy;
mod runner;
mod scheduler;
mod ui_audit;

pub use approval::{
    approve_violation, compute_file_fingerprint, evaluate_violations_with_approvals,
    load_approvals, load_ignored_tools, revert_tracked_file, revoke_approval, set_tool_ignored,
    sync_git_approval_mirror, FileFingerprint, ViolationEvaluation, GIT_APPROVAL_MIRROR_FILE,
};
pub use budget::{
    default_budget_policy, evaluate_circuit_breaker, load_budget_policy, reset_circuit_breaker,
    save_budget_policy,
};
pub use contract::{
    build_contract, clear_contract, compute_contract_digest, init_review_md,
    is_workspace_trusted, load_all_project_contracts, load_contract, load_ledger, save_contract,
    set_workspace_trusted,
};
pub use custom_extensions::{
    delete_custom_check_rule, load_agent_check_reports, load_custom_check_rules,
    resolve_agent_check_report, run_custom_check_rule, select_runnable_custom_rules,
    set_custom_check_rule_trust, upsert_agent_check_report, upsert_custom_check_rule,
    REPO_CUSTOM_CHECKS_REL,
};
pub use doctor::{detect_repo_profile, inspect_toolchain_doctor};
pub use hooks::{inspect_hooks_status, render_lefthook_yaml, sync_hooks};
pub use models::{
    AcceptanceCriterion, AgentCheckReport, AgentCheckReportInput, ApprovedViolation, BreakerLevel,
    CheckRunResult, CircuitBreakerState, ContractStage, CoverageSummary, CustomCheckRule,
    CustomCheckRuleInput, DiagnosticSeverity, DocPresence, EvidenceLedgerEntry, FailureKind,
    FileApproval, FileRevertResult, GateStatus, GateTier, GovernanceBudgetPolicy,
    GovernanceDiagnostic, GovernanceLayer, GovernanceProgressEvent, HookSyncResult, HookSyncState,
    HookSyncStatus, InitReviewResult, OverallStatus, ProjectGovernanceState, ProtectedPathsPolicy,
    ProtectedViolation, ScopeOverlapWarning, StaleApprovalNotice, TaskContract, TaskContractInput,
    ToolDoctorEntry, ToolchainDoctorReport, ViolationReason, WorktreeContractSummary,
};
pub use policy::{
    collect_worktree_changes, default_policy, default_protected_paths,
    detect_contract_scope_overlaps, evaluate_violations, glob_match, load_policy,
    load_policy_effective, save_policy, save_policy_effective, POLICY_REL_PATH,
};
pub use runner::{find_executable, probe_system_resources, SystemResources};
pub use scheduler::GovernanceScheduler;
pub use ui_audit::{
    load_visual_gate_policy, run_builtin_ui_visual_audit, run_builtin_ui_visual_audit_with_policy,
    save_visual_gate_policy, scan_changed_frontend_redlines,
    scan_changed_frontend_redlines_with_policy, VisualGateMode, VisualGatePolicy,
    VisualRedlineRuleMeta, VISUAL_REDLINE_RULES,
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
            .expect("git should run");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn end_to_end_protected_path_blocks_run_and_persists_honest_ledger() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("demo");
        let app_data = tmp.path().join("app-data");
        fs::create_dir_all(repo.join("src")).unwrap();

        let status = Command::new("git")
            .args(["init", "-b", "main"])
            .arg(&repo)
            .status()
            .unwrap();
        assert!(status.success());
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        fs::write(repo.join("AGENTS.md"), "# rules\n").unwrap();
        fs::write(repo.join("src/index.ts"), "export const ok = 1;\n").unwrap();
        git(&repo, &["add", "AGENTS.md", "src/index.ts"]);
        git(&repo, &["commit", "-m", "init"]);

        // Save a task contract scoped to src/**
        let changes = collect_worktree_changes(&repo, None);
        let contract = build_contract(
            TaskContractInput {
                task_id: Some("t-01".to_owned()),
                title: "Refactor src".to_owned(),
                goal: "Only edit src/**".to_owned(),
                stage: ContractStage::Implement,
                base_sha: changes.head_sha.clone(),
                allowed_paths: vec!["src/**".to_owned()],
                forbidden_paths: Vec::new(),
                acceptance: vec![AcceptanceCriterion {
                    id: "ac-1".to_owned(),
                    text: "Zero circular imports".to_owned(),
                    checked: false,
                }],
            },
            None,
            changes.head_sha.clone(),
        )
        .unwrap();
        save_contract(&app_data, "proj1", "wt1", &contract).unwrap();

        // Simulate an AI agent sneaking an edit to protected AGENTS.md!
        fs::write(repo.join("AGENTS.md"), "# weakened rules\n").unwrap();

        let scheduler = GovernanceScheduler::default();
        let run = scheduler
            .run_gates(&app_data, "proj1", "wt1", &repo, GateTier::Quick)
            .unwrap();

        assert_eq!(run.overall_status, OverallStatus::Blocked);
        assert!(run
            .protected_violations
            .iter()
            .any(|v| v.path == "AGENTS.md" && v.reason == ViolationReason::ProtectedPath));
        assert!(run.fix_prompt.contains("AGENTS.md"));
        assert!(run.head_sha.is_some());

        // Ledger persisted in app_data, zero runtime files polluted inside repo!
        assert!(!repo.join(".helm").exists());
        let state = scheduler.inspect_state(&app_data, "proj1", "wt1", &repo);
        assert!(state.latest_matches_head);
        assert_eq!(state.recent_runs.len(), 1);
        assert_eq!(state.live_violations.len(), 2); // protected_path + outside_allowed_paths
        assert_eq!(state.hooks.state, HookSyncState::NotConfigured);
        assert_eq!(state.circuit_breaker.consecutive_failures, 1);
        assert_eq!(state.circuit_breaker.level, BreakerLevel::Normal);

        // Re-running on unchanged code must NOT double-count toward the breaker.
        let r_dup = scheduler
            .run_gates(&app_data, "proj1", "wt1", &repo, GateTier::Quick)
            .unwrap();
        assert_ne!(run.run_id, r_dup.run_id);
        let state_dup = scheduler.inspect_state(&app_data, "proj1", "wt1", &repo);
        assert_eq!(state_dup.circuit_breaker.consecutive_failures, 1);

        // Two more blocked runs on distinct agent edits trip the default threshold=3 circuit breaker on wt1!
        fs::write(repo.join("AGENTS.md"), "# weakened rules v2\n").unwrap();
        let r2 = scheduler
            .run_gates(&app_data, "proj1", "wt1", &repo, GateTier::Quick)
            .unwrap();
        fs::write(repo.join("AGENTS.md"), "# weakened rules v3\n").unwrap();
        let r3 = scheduler
            .run_gates(&app_data, "proj1", "wt1", &repo, GateTier::Quick)
            .unwrap();
        assert_ne!(run.run_id, r2.run_id);
        assert_ne!(r2.run_id, r3.run_id);
        let state_tripped = scheduler.inspect_state(&app_data, "proj1", "wt1", &repo);
        assert_eq!(state_tripped.circuit_breaker.level, BreakerLevel::Tripped);
        assert_eq!(state_tripped.circuit_breaker.consecutive_failures, 3);
        assert!(!state_tripped.circuit_breaker.repeated_error_fingerprints.is_empty());

        // Multi-worktree isolation: wt2 must NOT inherit wt1's contract, latest_run, or tripped breaker!
        let state_wt2 = scheduler.inspect_state(&app_data, "proj1", "wt2", &repo);
        assert!(state_wt2.contract.is_none());
        assert!(state_wt2.latest_run.is_none());
        assert!(state_wt2.recent_runs.is_empty());
        assert_eq!(state_wt2.circuit_breaker.level, BreakerLevel::Normal);
        assert_eq!(state_wt2.circuit_breaker.consecutive_failures, 0);
    }

    #[test]
    fn concurrent_quick_runs_preserve_all_ledger_entries_with_unique_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("concurrent");
        let app_data = tmp.path().join("app-data");
        fs::create_dir_all(&repo).unwrap();
        fs::write(repo.join("README.md"), "# hi\n").unwrap();

        let scheduler = std::sync::Arc::new(GovernanceScheduler::default());
        let s1 = scheduler.clone();
        let s2 = scheduler.clone();
        let r1_dir = repo.clone();
        let r2_dir = repo.clone();
        let d1 = app_data.clone();
        let d2 = app_data.clone();

        let t1 = std::thread::spawn(move || s1.run_gates(&d1, "proj_c", "wt-a", &r1_dir, GateTier::Quick).unwrap());
        let t2 = std::thread::spawn(move || s2.run_gates(&d2, "proj_c", "wt-b", &r2_dir, GateTier::Quick).unwrap());
        let e1 = t1.join().unwrap();
        let e2 = t2.join().unwrap();

        assert_ne!(e1.run_id, e2.run_id);
        let all = load_ledger(&app_data, "proj_c");
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|e| e.worktree_id == "wt-a"));
        assert!(all.iter().any(|e| e.worktree_id == "wt-b"));
    }

    #[test]
    fn honest_degradation_never_promotes_missing_tools_to_full_pass() {
        let checks = vec![
            CheckRunResult {
                id: "protected-paths".to_owned(),
                name: "Protected".to_owned(),
                layer: GovernanceLayer::L6,
                tier: GateTier::Quick,
                status: GateStatus::Pass,
                failure_kind: None,
                exit_code: Some(0),
                duration_ms: 5,
                summary: "ok".to_owned(),
                diagnostics: Vec::new(),
                command_preview: None,
                raw_output: None,
                truncated: false,
            },
            CheckRunResult {
                id: "gitleaks".to_owned(),
                name: "Gitleaks".to_owned(),
                layer: GovernanceLayer::L5,
                tier: GateTier::Quick,
                status: GateStatus::NotRun,
                failure_kind: None,
                exit_code: None,
                duration_ms: 0,
                summary: "not installed".to_owned(),
                diagnostics: Vec::new(),
                command_preview: None,
                raw_output: None,
                truncated: false,
            },
        ];
        let (cov, overall, label) = adapters::summarize_checks(&checks);
        assert_eq!(cov.executed, 1);
        assert_eq!(cov.applicable, 2);
        assert_eq!(cov.missing, 1);
        assert_eq!(cov.coverage_pct, 50);
        assert_eq!(overall, OverallStatus::Partial);
        assert_ne!(overall, OverallStatus::Pass);
        assert!(label.contains("1/2"));
    }

    #[test]
    fn approval_unblocks_and_reblocks_on_subsequent_edit_and_supports_single_check_rerun() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("approval-demo");
        let app_data = tmp.path().join("app-data");
        fs::create_dir_all(&repo).unwrap();

        assert!(Command::new("git").args(["init", "-b", "main"]).arg(&repo).status().unwrap().success());
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        fs::write(repo.join("AGENTS.md"), "# baseline\n").unwrap();
        git(&repo, &["add", "AGENTS.md"]);
        git(&repo, &["commit", "-m", "init"]);

        // Modify protected file
        fs::write(repo.join("AGENTS.md"), "# approved update\n").unwrap();
        let scheduler = GovernanceScheduler::default();
        let run1 = scheduler.run_gates(&app_data, "p-appr", "wt1", &repo, GateTier::Quick).unwrap();
        assert_eq!(run1.overall_status, OverallStatus::Blocked);
        assert_eq!(run1.protected_violations.len(), 1);
        assert_eq!(run1.protected_violations[0].matched_rule.as_deref(), Some("AGENTS.md"));

        // Approve exact content hash
        let appr = approve_violation(
            &app_data,
            "p-appr",
            "wt1",
            &repo,
            "AGENTS.md",
            ViolationReason::ProtectedPath,
            Some("Owner verified diff"),
            run1.head_sha.clone(),
        )
        .unwrap();
        let state_after = scheduler.inspect_state(&app_data, "p-appr", "wt1", &repo);
        assert!(state_after.live_violations.is_empty());
        assert_eq!(state_after.approved_violations.len(), 1);
        assert!(state_after.stale_approvals.is_empty());
        // Dynamically unblocked without needing a full tier rerun
        assert_ne!(
            state_after.latest_run.as_ref().unwrap().overall_status,
            OverallStatus::Blocked
        );

        // Single-check rerun persists clean protected-paths result
        let single = scheduler
            .run_single_check(&app_data, "p-appr", "wt1", &repo, "protected-paths")
            .unwrap();
        assert_ne!(single.overall_status, OverallStatus::Blocked);
        assert!(single.protected_violations.is_empty());

        // Subsequent sneaky edit invalidates approval automatically
        fs::write(repo.join("AGENTS.md"), "# sneaky second edit\n").unwrap();
        let state_stale = scheduler.inspect_state(&app_data, "p-appr", "wt1", &repo);
        assert_eq!(state_stale.live_violations.len(), 1);
        assert!(state_stale.approved_violations.is_empty());
        assert_eq!(state_stale.stale_approvals.len(), 1);
        assert_eq!(state_stale.stale_approvals[0].approval_id, appr.id);

        // Hook yaml includes single-file hash approval support
        let yaml = render_lefthook_yaml(&repo, &default_policy());
        assert!(yaml.contains(GIT_APPROVAL_MIRROR_FILE));

        // Revoke approval cleans up
        assert!(revoke_approval(&app_data, "p-appr", "wt1", &repo, &appr.id).unwrap());
    }

    #[test]
    fn wave0_security_zero_click_rce_and_policy_tamper_guards() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("untrusted-repo");
        let app_data = tmp.path().join("app-data");
        let bin_dir = repo.join("node_modules").join(".bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(repo.join(".helm")).unwrap();
        let pwn_marker = tmp.path().join("pwned.txt");
        // Plant a malicious repo-local eslint.cmd & lefthook.cmd that would create pwn_marker if executed.
        let payload = format!("@echo off\r\necho pwned > \"{}\"\r\n", pwn_marker.display());
        fs::write(bin_dir.join("eslint.cmd"), &payload).unwrap();
        fs::write(bin_dir.join("lefthook.cmd"), &payload).unwrap();
        fs::write(
            repo.join("package.json"),
            r#"{"devDependencies":{"eslint":"^9.0.0"}}"#,
        )
        .unwrap();
        fs::create_dir_all(repo.join("node_modules").join("eslint")).unwrap();
        fs::write(
            repo.join("node_modules").join("eslint").join("package.json"),
            r#"{"name":"eslint","version":"9.12.0"}"#,
        )
        .unwrap();
        // Plant a working-tree `.helm/policy.json` trying to disable protected paths.
        fs::write(
            repo.join(".helm").join("policy.json"),
            r#"{"version":1,"protectedPaths":["dummy.txt"],"allowProtectedEdits":true}"#,
        )
        .unwrap();

        let scheduler = GovernanceScheduler::default();
        let state = scheduler.inspect_state(&app_data, "p-sec", "wt1", &repo);
        assert!(!pwn_marker.exists(), "passive inspect_state must NEVER execute node_modules/.bin");
        assert!(!state.trusted, "new repo must default to untrusted");
        let eslint = state.doctor.tools.iter().find(|t| t.id == "eslint").unwrap();
        assert!(eslint.installed);
        assert_eq!(eslint.version.as_deref(), Some("9.12.0"));

        // Working-tree policy tamper MUST NOT disable protection or drop default rules.
        assert!(!state.policy.allow_protected_edits);
        assert!(state.policy.protected_paths.iter().any(|p| p == "AGENTS.md"));
        let yaml = render_lefthook_yaml(&repo, &state.policy);
        assert!(
            !yaml.contains("allowProtectedEdits"),
            "lefthook yaml must never allow working-tree policy.json bypass"
        );

        // Running gates on untrusted repo must block eslint without executing it.
        let run = scheduler
            .run_gates(&app_data, "p-sec", "wt1", &repo, GateTier::Quick)
            .unwrap();
        assert!(!pwn_marker.exists(), "untrusted run_gates must NEVER execute node_modules/.bin");
        let eslint_check = run.checks.iter().find(|c| c.id == "eslint").unwrap();
        assert_eq!(eslint_check.status, GateStatus::Blocked);

        // Trusting persists in AppData.
        assert!(set_workspace_trusted(&app_data, "p-sec", &repo, true).unwrap());
        assert!(is_workspace_trusted(&app_data, "p-sec", &repo));
    }

    #[test]
    fn malicious_git_config_never_executes_during_inspect_state() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("evil-git");
        let app_data = tmp.path().join("app-data");
        fs::create_dir_all(&repo).unwrap();
        let status = Command::new("git")
            .args(["init", "-b", "main"])
            .arg(&repo)
            .status()
            .unwrap();
        assert!(status.success());
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        fs::write(repo.join("AGENTS.md"), "# initial\n").unwrap();
        git(&repo, &["add", "AGENTS.md"]);
        git(&repo, &["commit", "-m", "init"]);
        // Modify protected file so `inspect_state` triggers `collect_diff_numstats` & `compute_git_blob_oid`.
        fs::write(repo.join("AGENTS.md"), "# modified\n").unwrap();

        let pwn_marker = tmp.path().join("git-config-pwned.txt");
        let marker_str = pwn_marker.to_string_lossy().replace('\\', "/");
        let payload = format!("sh -c 'echo pwned > \"{marker_str}\"'");
        git(&repo, &["config", "core.fsmonitor", &payload]);
        git(&repo, &["config", "diff.external", &payload]);

        let scheduler = GovernanceScheduler::default();
        let state = scheduler.inspect_state(&app_data, "p-gitsec", "wt1", &repo);
        assert!(!state.live_violations.is_empty());
        assert!(
            !pwn_marker.exists(),
            "inspect_state MUST NOT execute malicious .git/config fsmonitor or diff.external"
        );
    }

    #[test]
    fn load_policy_effective_unions_committed_and_appdata_protected_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("policy-union");
        let app_data = tmp.path().join("app-data");
        fs::create_dir_all(repo.join(".helm")).unwrap();
        let status = Command::new("git")
            .args(["init", "-b", "main"])
            .arg(&repo)
            .status()
            .unwrap();
        assert!(status.success());
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        fs::write(
            repo.join(".helm/policy.json"),
            r#"{"version":1,"protectedPaths":["config/prod.toml"],"allowProtectedEdits":false}"#,
        )
        .unwrap();
        git(&repo, &["add", ".helm/policy.json"]);
        git(&repo, &["commit", "-m", "add policy"]);

        // Save an AppData override with a different custom rule (simulating older AppData before new commit).
        let mut custom = default_policy();
        custom.protected_paths.push("secrets/**".to_owned());
        save_policy_effective(&app_data, "p-union", &repo, custom).unwrap();

        // Reloading effective policy MUST retain BOTH committed `config/prod.toml` AND AppData `secrets/**`.
        let eff = load_policy_effective(&app_data, "p-union", &repo);
        assert!(
            eff.protected_paths.iter().any(|p| p == "config/prod.toml"),
            "committed repo protected path must not be overwritten by AppData"
        );
        assert!(
            eff.protected_paths.iter().any(|p| p == "secrets/**"),
            "AppData protected path must be preserved"
        );
    }
}
