//! Soft budget guardrails and deterministic retry circuit breaker
//! (inspired by AIWF Run Guard, zero external runtime dependencies).
//!
//! Persisted exclusively under Helm's app data directory (`governance/<project_id>/budget_policy.json`).

use crate::contract::{atomic_write_json, safe_project_dir};
use crate::models::{
    BreakerLevel, CircuitBreakerState, EvidenceLedgerEntry, GateStatus, GovernanceBudgetPolicy,
    OverallStatus,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub fn default_budget_policy() -> GovernanceBudgetPolicy {
    GovernanceBudgetPolicy {
        enabled: true,
        max_consecutive_failures: 3,
        max_session_cost_usd: 15.0,
        max_daily_cost_usd: 50.0,
    }
}

pub fn sanitize_budget_policy(mut policy: GovernanceBudgetPolicy) -> GovernanceBudgetPolicy {
    policy.max_consecutive_failures = policy.max_consecutive_failures.clamp(1, 20);
    if !policy.max_session_cost_usd.is_finite() || policy.max_session_cost_usd < 0.5 {
        policy.max_session_cost_usd = 15.0;
    } else {
        policy.max_session_cost_usd = (policy.max_session_cost_usd.min(5000.0) * 100.0).round() / 100.0;
    }
    if !policy.max_daily_cost_usd.is_finite() || policy.max_daily_cost_usd < 1.0 {
        policy.max_daily_cost_usd = 50.0;
    } else {
        policy.max_daily_cost_usd = (policy.max_daily_cost_usd.min(20000.0) * 100.0).round() / 100.0;
    }
    policy
}

pub fn load_budget_policy(data_root: &Path, project_id: &str) -> GovernanceBudgetPolicy {
    let Ok(dir) = safe_project_dir(data_root, project_id) else {
        return default_budget_policy();
    };
    let path = dir.join("budget_policy.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return default_budget_policy();
    };
    serde_json::from_str::<GovernanceBudgetPolicy>(&raw)
        .map(sanitize_budget_policy)
        .unwrap_or_else(|_| default_budget_policy())
}

pub fn save_budget_policy(
    data_root: &Path,
    project_id: &str,
    policy: GovernanceBudgetPolicy,
) -> Result<GovernanceBudgetPolicy, String> {
    let dir = safe_project_dir(data_root, project_id)?;
    let sanitized = sanitize_budget_policy(policy);
    atomic_write_json(&dir.join("budget_policy.json"), &sanitized)?;
    Ok(sanitized)
}

/// Evaluates consecutive gate failures on a worktree from newest-first Evidence Ledger history.
/// A single `Pass` or `Partial` run resets the consecutive failure streak immediately.
pub fn evaluate_circuit_breaker(
    recent_runs: &[EvidenceLedgerEntry],
    worktree_id: &str,
    policy: &GovernanceBudgetPolicy,
) -> CircuitBreakerState {
    let threshold = policy.max_consecutive_failures.clamp(1, 20);
    if !policy.enabled {
        return CircuitBreakerState {
            level: BreakerLevel::Normal,
            consecutive_failures: 0,
            threshold,
            repeated_error_fingerprints: Vec::new(),
            message: "连续失败熔断护栏已暂停".to_owned(),
        };
    }

    // Strictly isolate circuit breaker evaluation to the requested worktree;
    // never bleed failures from another worktree into a clean/fresh worktree.
    let worktree_runs: Vec<&EvidenceLedgerEntry> = recent_runs
        .iter()
        .filter(|r| r.worktree_id == worktree_id)
        .collect();

    let mut consecutive = 0u32;
    let mut fp_counts: BTreeMap<String, u32> = BTreeMap::new();

    for run in worktree_runs {
        match run.overall_status {
            OverallStatus::Fail | OverallStatus::Blocked => {
                consecutive += 1;
                for check in &run.checks {
                    if !matches!(check.status, GateStatus::Fail | GateStatus::Blocked) {
                        continue;
                    }
                    if check.diagnostics.is_empty() {
                        *fp_counts.entry(check.id.clone()).or_insert(0) += 1;
                    } else {
                        for d in check.diagnostics.iter().take(6) {
                            let loc = match (&d.file, d.line) {
                                (Some(f), Some(l)) => format!("{f}:{l}"),
                                (Some(f), None) => f.clone(),
                                _ => d.rule_id.clone().unwrap_or_else(|| check.id.clone()),
                            };
                            let key = format!("{} · {}", check.id, loc);
                            *fp_counts.entry(key).or_insert(0) += 1;
                        }
                    }
                }
            }
            OverallStatus::Pass | OverallStatus::Partial | OverallStatus::NotRun => break,
        }
    }

    let mut repeated: Vec<(String, u32)> = fp_counts
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .collect();
    repeated.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let repeated_error_fingerprints: Vec<String> = repeated
        .into_iter()
        .take(5)
        .map(|(fp, count)| format!("{fp}（重复 {count} 次）"))
        .collect();

    if consecutive >= threshold {
        CircuitBreakerState {
            level: BreakerLevel::Tripped,
            consecutive_failures: consecutive,
            threshold,
            repeated_error_fingerprints,
            message: format!(
                "触发重试熔断：当前工作树已连续 {consecutive} 次门禁未通过/受阻（阈值 {threshold}），建议暂停外部 Agent 自动重试，改为人工定位根因或收窄任务合同。"
            ),
        }
    } else if consecutive > 0 && consecutive + 1 >= threshold {
        CircuitBreakerState {
            level: BreakerLevel::Warn,
            consecutive_failures: consecutive,
            threshold,
            repeated_error_fingerprints,
            message: format!(
                "熔断预警：当前工作树已连续 {consecutive} 次未通过（再失败 1 次将触发阈值 {threshold} 熔断）。"
            ),
        }
    } else {
        CircuitBreakerState {
            level: BreakerLevel::Normal,
            consecutive_failures: consecutive,
            threshold,
            repeated_error_fingerprints,
            message: if consecutive == 0 {
                "门禁状态正常，无连续失败堆积".to_owned()
            } else {
                format!("当前连续未通过 {consecutive}/{threshold} 次")
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        CheckRunResult, CoverageSummary, DiagnosticSeverity, GateTier, GovernanceDiagnostic,
        GovernanceLayer,
    };

    fn synthetic_run(wt: &str, overall: OverallStatus, file: Option<&str>) -> EvidenceLedgerEntry {
        let diag = file.map(|f| GovernanceDiagnostic {
            tool_id: "tsc".to_owned(),
            layer: GovernanceLayer::L3,
            severity: DiagnosticSeverity::Error,
            rule_id: Some("TS2322".to_owned()),
            file: Some(f.to_owned()),
            line: Some(12),
            column: None,
            message: "type mismatch".to_owned(),
        });
        EvidenceLedgerEntry {
            run_id: "run-test".to_owned(),
            project_id: "p1".to_owned(),
            worktree_id: wt.to_owned(),
            worktree_path: "E:/repo".to_owned(),
            branch: Some("main".to_owned()),
            head_sha: Some("abcdef12".to_owned()),
            dirty_fingerprint: "fp".to_owned(),
            contract_id: None,
            contract_digest: None,
            tier: GateTier::Quick,
            overall_status: overall,
            verdict_label: "test".to_owned(),
            coverage: CoverageSummary::default(),
            protected_violations: Vec::new(),
            checks: vec![CheckRunResult {
                id: "tsc".to_owned(),
                name: "tsc".to_owned(),
                layer: GovernanceLayer::L3,
                tier: GateTier::PreCommit,
                status: if overall == OverallStatus::Pass {
                    GateStatus::Pass
                } else {
                    GateStatus::Fail
                },
                exit_code: Some(if overall == OverallStatus::Pass { 0 } else { 1 }),
                duration_ms: 10,
                summary: "test".to_owned(),
                diagnostics: diag.into_iter().collect(),
                command_preview: None,
                raw_output: None,
                truncated: false,
            }],
            fix_prompt: String::new(),
            started_at: "2026-12-06T00:00:00Z".to_owned(),
            finished_at: "2026-12-06T00:00:01Z".to_owned(),
            duration_ms: 10,
        }
    }

    #[test]
    fn circuit_breaker_trips_on_consecutive_failures_and_resets_after_pass() {
        let policy = default_budget_policy(); // threshold = 3
        let runs = vec![
            synthetic_run("wt1", OverallStatus::Fail, Some("ui/src/a.ts")),
            synthetic_run("wt1", OverallStatus::Blocked, Some("ui/src/a.ts")),
            synthetic_run("wt1", OverallStatus::Fail, Some("ui/src/a.ts")),
            synthetic_run("wt1", OverallStatus::Pass, None),
        ];
        let tripped = evaluate_circuit_breaker(&runs, "wt1", &policy);
        assert_eq!(tripped.level, BreakerLevel::Tripped);
        assert_eq!(tripped.consecutive_failures, 3);
        assert!(!tripped.repeated_error_fingerprints.is_empty());
        assert!(tripped.repeated_error_fingerprints[0].contains("ui/src/a.ts:12"));

        // A new passing run at index 0 immediately resets the streak.
        let mut recovered_runs = vec![synthetic_run("wt1", OverallStatus::Pass, None)];
        recovered_runs.extend(runs);
        let normal = evaluate_circuit_breaker(&recovered_runs, "wt1", &policy);
        assert_eq!(normal.level, BreakerLevel::Normal);
        assert_eq!(normal.consecutive_failures, 0);
    }

    #[test]
    fn budget_policy_roundtrips_and_clamps_values() {
        let tmp = tempfile::tempdir().unwrap();
        let saved = save_budget_policy(
            tmp.path(),
            "proj_demo",
            GovernanceBudgetPolicy {
                enabled: true,
                max_consecutive_failures: 99,
                max_session_cost_usd: 12.345,
                max_daily_cost_usd: -1.0,
            },
        )
        .unwrap();
        assert_eq!(saved.max_consecutive_failures, 20);
        assert!((saved.max_session_cost_usd - 12.35).abs() < 0.001);
        assert!((saved.max_daily_cost_usd - 50.0).abs() < 0.001);

        let loaded = load_budget_policy(tmp.path(), "proj_demo");
        assert_eq!(loaded.max_consecutive_failures, 20);
        assert!((loaded.max_session_cost_usd - 12.35).abs() < 0.001);
    }

    #[test]
    fn circuit_breaker_does_not_leak_across_worktrees() {
        let policy = default_budget_policy();
        let runs = vec![
            synthetic_run("wt-a", OverallStatus::Fail, Some("ui/src/a.ts")),
            synthetic_run("wt-a", OverallStatus::Fail, Some("ui/src/a.ts")),
            synthetic_run("wt-a", OverallStatus::Fail, Some("ui/src/a.ts")),
        ];
        assert_eq!(
            evaluate_circuit_breaker(&runs, "wt-a", &policy).level,
            BreakerLevel::Tripped
        );
        let wt_b = evaluate_circuit_breaker(&runs, "wt-b", &policy);
        assert_eq!(wt_b.level, BreakerLevel::Normal);
        assert_eq!(wt_b.consecutive_failures, 0);
    }
}
