//! Soft budget guardrails and deterministic retry circuit breaker
//! (inspired by AIWF Run Guard, zero external runtime dependencies).
//!
//! Persisted exclusively under Helm's app data directory (`governance/<project_id>/budget_policy.json`).

use crate::contract::{atomic_write_json, safe_project_dir};
use crate::models::{
    now_iso, BreakerLevel, CircuitBreakerState, EvidenceLedgerEntry, FailureKind, GateStatus,
    GovernanceBudgetPolicy, OverallStatus,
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
        breaker_reset_at: None,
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
    if let Some(ref mut ts) = policy.breaker_reset_at {
        let trimmed = ts.trim().to_owned();
        if trimmed.is_empty() {
            policy.breaker_reset_at = None;
        } else {
            *ts = trimmed;
        }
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

pub fn reset_circuit_breaker(
    data_root: &Path,
    project_id: &str,
) -> Result<GovernanceBudgetPolicy, String> {
    let mut policy = load_budget_policy(data_root, project_id);
    policy.breaker_reset_at = Some(now_iso());
    save_budget_policy(data_root, project_id, policy)
}

fn is_real_code_failure_check(check: &crate::models::CheckRunResult) -> bool {
    if check.status != GateStatus::Fail {
        return false;
    }
    !matches!(
        check.failure_kind,
        Some(
            FailureKind::EnvironmentBlocked
                | FailureKind::Timeout
                | FailureKind::ResourceGuard
                | FailureKind::UntrustedWorkspace
                | FailureKind::Canceled
        )
    )
}

/// Evaluates consecutive REAL code-defect failures on a worktree from newest-first Evidence Ledger history:
/// 1. Honors manual `breaker_reset_at` timestamp (ignores runs prior to reset).
/// 2. Ignores single-check manual reruns (`single_check_only = true`).
/// 3. Isolates streak evaluation to the active `tier` of the newest full run (Quick never clears/pollutes PreCommit).
/// 4. Ignores host environment blockers, resource guards, untrusted workspace blocks, timeouts, and cancellations.
/// 5. Deduplicates consecutive identical `(head_sha, dirty_fingerprint)` snapshots so clicking re-check on unchanged code never trips the breaker.
/// 6. Supports Same-Defect Fuse: trips when the exact same code-defect fingerprint fails >= 2 distinct snapshots in a row (if threshold >= 2).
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
            same_defect_fused: None,
            active_tier: None,
        };
    }

    let reset_cutoff = policy.breaker_reset_at.as_deref();
    let eligible_runs: Vec<&EvidenceLedgerEntry> = recent_runs
        .iter()
        .filter(|r| r.worktree_id == worktree_id)
        .filter(|r| !r.single_check_only)
        .filter(|r| reset_cutoff.is_none_or(|cut| r.finished_at.as_str() > cut))
        .collect();

    let Some(active_tier) = eligible_runs.first().map(|r| r.tier) else {
        return CircuitBreakerState {
            level: BreakerLevel::Normal,
            consecutive_failures: 0,
            threshold,
            repeated_error_fingerprints: Vec::new(),
            message: "门禁状态正常，无连续失败堆积".to_owned(),
            same_defect_fused: None,
            active_tier: None,
        };
    };

    let tier_runs: Vec<&EvidenceLedgerEntry> = eligible_runs
        .into_iter()
        .filter(|r| r.tier == active_tier)
        .collect();

    let mut consecutive = 0u32;
    let mut fp_counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut last_snapshot_sig: Option<(Option<&str>, &str)> = None;

    for run in tier_runs {
        // Ignore pure environment/resource/untrusted/timeout blocks without breaking or incrementing streak.
        let real_failed_checks: Vec<&crate::models::CheckRunResult> = run
            .checks
            .iter()
            .filter(|c| is_real_code_failure_check(c))
            .collect();

        let has_protected_violation = !run.protected_violations.is_empty();
        if real_failed_checks.is_empty() && !has_protected_violation {
            let has_env_or_infra_block = run.checks.iter().any(|c| {
                matches!(
                    c.failure_kind,
                    Some(
                        FailureKind::EnvironmentBlocked
                            | FailureKind::Timeout
                            | FailureKind::ResourceGuard
                            | FailureKind::UntrustedWorkspace
                            | FailureKind::Canceled
                    )
                )
            });
            if has_env_or_infra_block {
                continue;
            }
            match run.overall_status {
                OverallStatus::Pass | OverallStatus::Partial | OverallStatus::NotRun => break,
                OverallStatus::Blocked | OverallStatus::Fail => {
                    // Blocked by host environment/resource/trust/timeout only: does not count as AI code retry failure.
                    continue;
                }
            }
        }

        let snap_sig = (run.head_sha.as_deref(), run.dirty_fingerprint.as_str());
        if last_snapshot_sig == Some(snap_sig) {
            // Same unchanged code re-checked manually — collapse into the existing snapshot failure.
            continue;
        }
        last_snapshot_sig = Some(snap_sig);

        consecutive += 1;
        for v in run.protected_violations.iter().take(6) {
            let key = format!("protected-paths · {}", v.path);
            *fp_counts.entry(key).or_insert(0) += 1;
        }
        for check in real_failed_checks {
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

    let mut repeated: Vec<(String, u32)> = fp_counts
        .into_iter()
        .filter(|(_, count)| *count >= 2)
        .collect();
    repeated.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let same_defect_fused = repeated
        .first()
        .filter(|(_, count)| *count >= 2 && consecutive >= 2)
        .map(|(fp, _)| fp.clone());
    let repeated_error_fingerprints: Vec<String> = repeated
        .into_iter()
        .take(5)
        .map(|(fp, count)| format!("{fp}（重复 {count} 次）"))
        .collect();

    if consecutive >= threshold || (same_defect_fused.is_some() && threshold >= 2) {
        let fuse_msg = if consecutive < threshold {
            if let Some(ref fp) = same_defect_fused {
                format!("同一代码缺陷「{fp}」已在连续 2 个改动版本中反复失败，触发同错熔断；请暂停盲改并由独立 Agent 定位根因。")
            } else {
                format!("当前档位在连续 {consecutive} 个改动版本中均未通过代码检查（阈值 {threshold}），建议暂停自动重试并由 Agent 独立定位根因。")
            }
        } else {
            format!("当前档位在连续 {consecutive} 个改动版本中均未通过代码检查（阈值 {threshold}），建议暂停自动重试并由 Agent 独立定位根因。")
        };
        CircuitBreakerState {
            level: BreakerLevel::Tripped,
            consecutive_failures: consecutive,
            threshold,
            repeated_error_fingerprints,
            message: fuse_msg,
            same_defect_fused,
            active_tier: Some(active_tier),
        }
    } else if consecutive > 0 && consecutive + 1 >= threshold {
        CircuitBreakerState {
            level: BreakerLevel::Warn,
            consecutive_failures: consecutive,
            threshold,
            repeated_error_fingerprints,
            message: format!(
                "连续 {consecutive} 个改动版本未通过（再失败 1 次将达到阈值 {threshold}）。"
            ),
            same_defect_fused,
            active_tier: Some(active_tier),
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
            same_defect_fused: None,
            active_tier: Some(active_tier),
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

    fn synthetic_run_ext(
        wt: &str,
        tier: GateTier,
        overall: OverallStatus,
        file: Option<&str>,
        fp: &str,
        failure_kind: Option<FailureKind>,
        single_check_only: bool,
        finished_at: &str,
    ) -> EvidenceLedgerEntry {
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
            run_id: format!("run-{fp}"),
            project_id: "p1".to_owned(),
            worktree_id: wt.to_owned(),
            worktree_path: "E:/repo".to_owned(),
            branch: Some("main".to_owned()),
            head_sha: Some("abcdef12".to_owned()),
            dirty_fingerprint: fp.to_owned(),
            contract_id: None,
            contract_digest: None,
            tier,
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
                failure_kind,
                exit_code: Some(if overall == OverallStatus::Pass { 0 } else { 1 }),
                duration_ms: 10,
                summary: "test".to_owned(),
                diagnostics: diag.into_iter().collect(),
                command_preview: None,
                raw_output: None,
                truncated: false,
            }],
            fix_prompt: String::new(),
            started_at: finished_at.to_owned(),
            finished_at: finished_at.to_owned(),
            duration_ms: 10,
            single_check_only,
        }
    }

    #[test]
    fn circuit_breaker_trips_only_on_distinct_code_defects_and_honors_env_dedup_tier_and_reset() {
        let mut policy = default_budget_policy(); // threshold = 3
        let runs = vec![
            synthetic_run_ext("wt1", GateTier::PreCommit, OverallStatus::Fail, Some("ui/src/a.ts"), "fp-3", Some(FailureKind::CodeDefect), false, "2026-12-06T00:03:00Z"),
            // Duplicate unchanged snapshot should NOT double-count.
            synthetic_run_ext("wt1", GateTier::PreCommit, OverallStatus::Fail, Some("ui/src/a.ts"), "fp-3", Some(FailureKind::CodeDefect), false, "2026-12-06T00:02:30Z"),
            // Environment blocker should NOT increment streak.
            synthetic_run_ext("wt1", GateTier::PreCommit, OverallStatus::Fail, None, "fp-env", Some(FailureKind::EnvironmentBlocked), false, "2026-12-06T00:02:15Z"),
            // Single-check manual rerun should NOT increment streak.
            synthetic_run_ext("wt1", GateTier::PreCommit, OverallStatus::Fail, Some("ui/src/a.ts"), "fp-single", Some(FailureKind::CodeDefect), true, "2026-12-06T00:02:10Z"),
            synthetic_run_ext("wt1", GateTier::PreCommit, OverallStatus::Fail, Some("ui/src/a.ts"), "fp-2", Some(FailureKind::CodeDefect), false, "2026-12-06T00:02:00Z"),
            synthetic_run_ext("wt1", GateTier::PreCommit, OverallStatus::Fail, Some("ui/src/a.ts"), "fp-1", Some(FailureKind::CodeDefect), false, "2026-12-06T00:01:00Z"),
            synthetic_run_ext("wt1", GateTier::PreCommit, OverallStatus::Pass, None, "fp-0", None, false, "2026-12-06T00:00:00Z"),
        ];
        let tripped = evaluate_circuit_breaker(&runs, "wt1", &policy);
        assert_eq!(tripped.level, BreakerLevel::Tripped);
        assert_eq!(tripped.consecutive_failures, 3);
        assert!(tripped.same_defect_fused.as_deref().is_some_and(|s| s.contains("ui/src/a.ts:12")));

        // Manual reset clears previous streak immediately.
        policy.breaker_reset_at = Some("2026-12-06T00:04:00Z".to_owned());
        let reset = evaluate_circuit_breaker(&runs, "wt1", &policy);
        assert_eq!(reset.level, BreakerLevel::Normal);
        assert_eq!(reset.consecutive_failures, 0);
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
                breaker_reset_at: None,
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
            synthetic_run_ext("wt-a", GateTier::Quick, OverallStatus::Fail, Some("ui/src/a.ts"), "fp-3", Some(FailureKind::CodeDefect), false, "2026-12-06T00:03:00Z"),
            synthetic_run_ext("wt-a", GateTier::Quick, OverallStatus::Fail, Some("ui/src/a.ts"), "fp-2", Some(FailureKind::CodeDefect), false, "2026-12-06T00:02:00Z"),
            synthetic_run_ext("wt-a", GateTier::Quick, OverallStatus::Fail, Some("ui/src/a.ts"), "fp-1", Some(FailureKind::CodeDefect), false, "2026-12-06T00:01:00Z"),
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
