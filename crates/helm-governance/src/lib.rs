//! Helm local deterministic AI engineering governance engine (V1 + V2).
//!
//! Strict acyclic module layering:
//! `models` / `runner` -> `policy` / `cycle_scan` -> `contract` / `doctor` -> `budget` / `hooks` / `adapters` -> `scheduler`.

mod adapters;
mod budget;
mod contract;
mod cycle_scan;
mod doctor;
mod hooks;
mod models;
mod policy;
mod runner;
mod scheduler;

pub use budget::{
    default_budget_policy, evaluate_circuit_breaker, load_budget_policy, save_budget_policy,
};
pub use contract::{
    build_contract, clear_contract, compute_contract_digest, init_review_md, load_contract,
    load_ledger, save_contract,
};
pub use doctor::{detect_repo_profile, inspect_toolchain_doctor};
pub use hooks::{inspect_hooks_status, render_lefthook_yaml, sync_hooks};
pub use models::{
    AcceptanceCriterion, BreakerLevel, CheckRunResult, CircuitBreakerState, ContractStage,
    CoverageSummary, DiagnosticSeverity, DocPresence, EvidenceLedgerEntry, GateStatus, GateTier,
    GovernanceBudgetPolicy, GovernanceDiagnostic, GovernanceLayer, HookSyncResult, HookSyncState,
    HookSyncStatus, InitReviewResult, OverallStatus, ProjectGovernanceState, ProtectedPathsPolicy,
    ProtectedViolation, TaskContract, TaskContractInput, ToolDoctorEntry, ToolchainDoctorReport,
    ViolationReason,
};
pub use policy::{
    collect_worktree_changes, default_policy, default_protected_paths, evaluate_violations,
    glob_match, load_policy, save_policy, POLICY_REL_PATH,
};
pub use runner::{find_executable, probe_system_resources, SystemResources};
pub use scheduler::GovernanceScheduler;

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

        // Two more blocked runs trip the default threshold=3 circuit breaker on wt1!
        let r2 = scheduler
            .run_gates(&app_data, "proj1", "wt1", &repo, GateTier::Quick)
            .unwrap();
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
                exit_code: Some(0),
                duration_ms: 5,
                summary: "ok".to_owned(),
                diagnostics: Vec::new(),
                command_preview: None,
                truncated: false,
            },
            CheckRunResult {
                id: "gitleaks".to_owned(),
                name: "Gitleaks".to_owned(),
                layer: GovernanceLayer::L5,
                tier: GateTier::Quick,
                status: GateStatus::NotRun,
                exit_code: None,
                duration_ms: 0,
                summary: "not installed".to_owned(),
                diagnostics: Vec::new(),
                command_preview: None,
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
}
