//! Concurrency & resource backpressure scheduler:
//! - Cancels any older in-flight check on the same `(project_id, worktree_id)` via Win32 Job Object.
//! - Limits light static gates to concurrency 2 and heavy compile/test gates to strictly serial 1.
//! - Blocks heavy runs early when free RAM (< 1024 MiB) or free disk (< 2048 MiB) is unsafe.

use crate::adapters::{
    check_tier_for_id, execute_single_check, execute_tier_checks_with_progress,
    rebuild_outcome_summary, run_protected_paths_check,
};
use crate::approval::{
    evaluate_violations_with_approvals, load_approvals, load_ignored_tools,
    sync_git_approval_mirror,
};
use crate::budget::{evaluate_circuit_breaker, load_budget_policy};
use crate::contract::{
    append_ledger, is_workspace_trusted, load_contract, load_ledger,
};
use crate::custom_extensions::{
    load_agent_check_reports, load_custom_check_rules, run_custom_check_rule,
    select_runnable_custom_rules,
};
use crate::doctor::inspect_toolchain_doctor;
use crate::hooks::inspect_hooks_status;
use crate::models::{
    now_iso, CheckRunResult, CoverageSummary, EvidenceLedgerEntry, GateStatus, GateTier,
    GovernanceLayer, GovernanceProgressEvent, OverallStatus, ProjectGovernanceState,
    ToolchainDoctorReport,
};
use crate::policy::{collect_worktree_changes, load_policy_effective};
use crate::runner::probe_system_resources;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MIN_HEAVY_FREE_RAM_MB: u64 = 1024;
const MIN_HEAVY_FREE_DISK_MB: u64 = 2048;
static RUN_ID_SEQ: AtomicU64 = AtomicU64::new(1);

fn apply_ignored_tools_filter(
    checks: &mut Vec<CheckRunResult>,
    ignored_tools: &[String],
    keep_check_id: Option<&str>,
) -> bool {
    if ignored_tools.is_empty() {
        return false;
    }
    let before = checks.len();
    checks.retain(|c| {
        if keep_check_id.is_some_and(|k| k == c.id) {
            return true;
        }
        !(c.status == GateStatus::NotRun && ignored_tools.iter().any(|id| id == &c.id))
    });
    checks.len() != before
}

struct CountingSemaphore {
    permits: Mutex<usize>,
    cvar: Condvar,
}

struct SemaphoreGuard<'a> {
    sem: &'a CountingSemaphore,
}

impl CountingSemaphore {
    fn new(max: usize) -> Self {
        Self {
            permits: Mutex::new(max),
            cvar: Condvar::new(),
        }
    }

    fn acquire(&self, is_canceled: &(dyn Fn() -> bool + Sync)) -> Option<SemaphoreGuard<'_>> {
        let mut guard = self.permits.lock().ok()?;
        while *guard == 0 {
            if is_canceled() {
                return None;
            }
            let (next, _) = self
                .cvar
                .wait_timeout(guard, std::time::Duration::from_millis(80))
                .ok()?;
            guard = next;
        }
        *guard -= 1;
        Some(SemaphoreGuard { sem: self })
    }
}

impl Drop for SemaphoreGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.sem.permits.lock() {
            *guard += 1;
            self.sem.cvar.notify_one();
        }
    }
}

pub struct GovernanceScheduler {
    active_runs: Mutex<HashMap<(String, String), Arc<AtomicBool>>>,
    ledger_lock: Mutex<()>,
    light_sem: CountingSemaphore,
    heavy_sem: CountingSemaphore,
}

impl Default for GovernanceScheduler {
    fn default() -> Self {
        Self {
            active_runs: Mutex::new(HashMap::new()),
            ledger_lock: Mutex::new(()),
            light_sem: CountingSemaphore::new(2),
            heavy_sem: CountingSemaphore::new(1),
        }
    }
}

impl GovernanceScheduler {
    pub fn is_running(&self, project_id: &str, worktree_id: &str) -> bool {
        self.active_runs
            .lock()
            .ok()
            .is_some_and(|m| m.contains_key(&(project_id.to_owned(), worktree_id.to_owned())))
    }

    pub fn cancel_worktree(&self, project_id: &str, worktree_id: &str) -> bool {
        if let Ok(map) = self.active_runs.lock() {
            if let Some(flag) = map.get(&(project_id.to_owned(), worktree_id.to_owned())) {
                flag.store(true, Ordering::Release);
                return true;
            }
        }
        false
    }

    pub fn inspect_state(
        &self,
        data_root: &Path,
        project_id: &str,
        worktree_id: &str,
        worktree: &Path,
    ) -> ProjectGovernanceState {
        let doctor = inspect_toolchain_doctor(project_id, worktree);
        self.inspect_state_with_doctor(data_root, project_id, worktree_id, worktree, doctor)
    }

    pub fn inspect_state_with_doctor(
        &self,
        data_root: &Path,
        project_id: &str,
        worktree_id: &str,
        worktree: &Path,
        doctor: ToolchainDoctorReport,
    ) -> ProjectGovernanceState {
        let policy = load_policy_effective(data_root, project_id, worktree);
        let trusted = is_workspace_trusted(data_root, project_id, worktree);
        let contract = load_contract(data_root, project_id, worktree_id);
        let approvals = load_approvals(data_root, project_id);
        let ignored_tools = load_ignored_tools(data_root, project_id);
        let changes = collect_worktree_changes(
            worktree,
            contract.as_ref().and_then(|c| c.base_sha.as_deref()),
        );
        sync_git_approval_mirror(worktree, worktree_id, &approvals);
        let eval = evaluate_violations_with_approvals(
            worktree,
            worktree_id,
            &changes.changed_files,
            &policy,
            contract.as_ref(),
            &approvals,
        );
        let live_violations = eval.active;
        let approved_violations = eval.approved;
        let stale_approvals = eval.stale;

        let mut recent_runs: Vec<EvidenceLedgerEntry> = load_ledger(data_root, project_id)
            .into_iter()
            .filter(|r| r.worktree_id == worktree_id)
            .collect();
        let latest_matches_head = recent_runs.first().is_some_and(|run| {
            run.head_sha == changes.head_sha && run.dirty_fingerprint == changes.dirty_fingerprint
        });
        if let Some(latest) = recent_runs.first_mut() {
            let mut changed = apply_ignored_tools_filter(&mut latest.checks, &ignored_tools, None);
            if latest_matches_head {
                let (live_protected_check, live_v) = run_protected_paths_check(
                    worktree,
                    worktree_id,
                    &changes,
                    &policy,
                    contract.as_ref(),
                    &approvals,
                );
                let prot_changed = latest
                    .checks
                    .iter()
                    .find(|c| c.id == "protected-paths")
                    .is_some_and(|prev| {
                        prev.status != live_protected_check.status
                            || prev.diagnostics.len() != live_protected_check.diagnostics.len()
                    });
                if prot_changed {
                    if let Some(slot) = latest.checks.iter_mut().find(|c| c.id == "protected-paths") {
                        *slot = live_protected_check;
                    }
                    latest.protected_violations = live_v;
                    changed = true;
                }
            }
            if changed {
                let (cov, overall, label, prompt) = rebuild_outcome_summary(
                    latest.tier,
                    &changes,
                    &policy,
                    contract.as_ref(),
                    &doctor,
                    &latest.checks,
                    &latest.protected_violations,
                );
                latest.coverage = cov;
                latest.overall_status = overall;
                latest.verdict_label = label;
                latest.fix_prompt = prompt;
            }
        }
        let latest_run = recent_runs.first().cloned();
        let running = self.is_running(project_id, worktree_id);
        let hooks = inspect_hooks_status(worktree);
        let budget_policy = load_budget_policy(data_root, project_id);
        let circuit_breaker = evaluate_circuit_breaker(&recent_runs, worktree_id, &budget_policy);
        let custom_rules = load_custom_check_rules(data_root, project_id, worktree);
        let agent_reports = load_agent_check_reports(
            data_root,
            project_id,
            Some(worktree_id),
            changes.head_sha.as_deref(),
        );

        ProjectGovernanceState {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            worktree_path: project_workspace::display_path(worktree),
            branch: changes.branch,
            head_sha: changes.head_sha,
            dirty_fingerprint: changes.dirty_fingerprint,
            doctor,
            policy,
            contract,
            live_violations,
            approved_violations,
            stale_approvals,
            ignored_tools,
            latest_run,
            recent_runs,
            latest_matches_head,
            running,
            trusted,
            hooks,
            budget_policy,
            circuit_breaker,
            custom_rules,
            agent_reports,
        }
    }

    pub fn run_gates(
        &self,
        data_root: &Path,
        project_id: &str,
        worktree_id: &str,
        worktree: &Path,
        tier: GateTier,
    ) -> Result<EvidenceLedgerEntry, String> {
        let (entry, _) = self.run_gates_with_progress(
            data_root,
            project_id,
            worktree_id,
            worktree,
            tier,
            &|_| {},
        )?;
        Ok(entry)
    }

    pub fn run_gates_with_progress(
        &self,
        data_root: &Path,
        project_id: &str,
        worktree_id: &str,
        worktree: &Path,
        tier: GateTier,
        emit: &(dyn Fn(GovernanceProgressEvent) + Sync),
    ) -> Result<(EvidenceLedgerEntry, ToolchainDoctorReport), String> {
        let key = (project_id.to_owned(), worktree_id.to_owned());
        let token = Arc::new(AtomicBool::new(false));
        {
            let mut map = self
                .active_runs
                .lock()
                .map_err(|_| "GOVERNANCE_LOCK_POISONED".to_owned())?;
            if let Some(prev) = map.insert(key.clone(), token.clone()) {
                prev.store(true, Ordering::Release);
            }
        }

        let _cleanup = ActiveRunGuard {
            map: &self.active_runs,
            key: key.clone(),
            token: token.clone(),
        };

        let is_canceled = || token.load(Ordering::Acquire);
        let sem = if tier.is_heavy() {
            &self.heavy_sem
        } else {
            &self.light_sem
        };
        let Some(_permit) = sem.acquire(&is_canceled) else {
            return Err("GOVERNANCE_CANCELED".to_owned());
        };

        emit(GovernanceProgressEvent {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            tier,
            phase: "prepare".to_owned(),
            check_id: None,
            check_name: Some("读取工作区与工具链".to_owned()),
            status: None,
            completed: 0,
            total: 1,
            duration_ms: None,
            summary: Some("正在扫描改动与可用检查工具…".to_owned()),
        });

        let started_at = now_iso();
        let timer = Instant::now();
        let doctor = inspect_toolchain_doctor(project_id, worktree);
        if is_canceled() {
            return Err("GOVERNANCE_CANCELED".to_owned());
        }
        let policy = load_policy_effective(data_root, project_id, worktree);
        let trusted = is_workspace_trusted(data_root, project_id, worktree);
        let contract = load_contract(data_root, project_id, worktree_id);
        let approvals = load_approvals(data_root, project_id);
        let ignored_tools = load_ignored_tools(data_root, project_id);
        let changes = collect_worktree_changes(
            worktree,
            contract.as_ref().and_then(|c| c.base_sha.as_deref()),
        );
        if is_canceled() {
            return Err("GOVERNANCE_CANCELED".to_owned());
        }
        sync_git_approval_mirror(worktree, worktree_id, &approvals);

        let run_id = {
            let seq = RUN_ID_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0u128, |d| d.as_nanos());
            let mut h = Sha256::new();
            h.update(project_id.as_bytes());
            h.update(worktree_id.as_bytes());
            h.update(started_at.as_bytes());
            h.update(nanos.to_le_bytes());
            h.update(seq.to_le_bytes());
            format!("run-{}", &format!("{:x}", h.finalize())[..12])
        };

        // Pre-flight system resource safety check for heavy (Tier 2 / Tier 3) runs.
        if tier.is_heavy() {
            let res = probe_system_resources(worktree);
            let low_ram = res.free_ram_mb.is_some_and(|mb| mb < MIN_HEAVY_FREE_RAM_MB);
            let low_disk = res.free_disk_mb.is_some_and(|mb| mb < MIN_HEAVY_FREE_DISK_MB);
            if low_ram || low_disk {
                let reason = format!(
                    "系统可用资源低于安全阈值（可用内存 {} MiB / 目标盘剩余 {} MiB），已自动暂停重型门禁以保护宿主机",
                    res.free_ram_mb.unwrap_or(0),
                    res.free_disk_mb.unwrap_or(0)
                );
                let blocked_check = CheckRunResult {
                    id: "resource-guard".to_owned(),
                    name: "宿主机资源背压守卫".to_owned(),
                    layer: GovernanceLayer::L6,
                    tier,
                    status: GateStatus::Blocked,
                    failure_kind: Some(crate::models::FailureKind::ResourceGuard),
                    exit_code: None,
                    duration_ms: 0,
                    summary: reason.clone(),
                    diagnostics: Vec::new(),
                    command_preview: None,
                    raw_output: None,
                    truncated: false,
                };
                let entry = EvidenceLedgerEntry {
                    run_id,
                    project_id: project_id.to_owned(),
                    worktree_id: worktree_id.to_owned(),
                    worktree_path: project_workspace::display_path(worktree),
                    branch: changes.branch,
                    head_sha: changes.head_sha,
                    dirty_fingerprint: changes.dirty_fingerprint,
                    contract_id: contract.as_ref().map(|c| c.task_id.clone()),
                    contract_digest: contract.as_ref().map(|c| c.contract_digest.clone()),
                    tier,
                    overall_status: OverallStatus::Blocked,
                    verdict_label: "受阻（可用内存或磁盘不足）".to_owned(),
                    coverage: CoverageSummary {
                        executed: 1,
                        applicable: 1,
                        missing: 0,
                        passed: 0,
                        failed: 0,
                        env_blocked: 0,
                        blocked: 1,
                        coverage_pct: 100,
                    },
                    protected_violations: Vec::new(),
                    checks: vec![blocked_check],
                    fix_prompt: reason,
                    started_at,
                    finished_at: now_iso(),
                    duration_ms: timer.elapsed().as_millis() as u64,
                    single_check_only: false,
                };
                if let Ok(_guard) = self.ledger_lock.lock() {
                    let _ = append_ledger(data_root, project_id, entry.clone());
                }
                return Ok((entry, doctor));
            }
        }

        let visual_policy = crate::ui_audit::load_visual_gate_policy(data_root, project_id);
        let mut outcome = execute_tier_checks_with_progress(
            worktree,
            worktree_id,
            tier,
            &changes,
            &policy,
            &visual_policy,
            contract.as_ref(),
            &approvals,
            &ignored_tools,
            &doctor,
            trusted,
            &is_canceled,
            &|phase, id, name, res, completed, total| {
                emit(GovernanceProgressEvent {
                    project_id: project_id.to_owned(),
                    worktree_id: worktree_id.to_owned(),
                    tier,
                    phase: phase.to_owned(),
                    check_id: Some(id.to_owned()),
                    check_name: Some(name.to_owned()),
                    status: res.map(|r| r.status),
                    completed,
                    total,
                    duration_ms: res.map(|r| r.duration_ms),
                    summary: res.map(|r| r.summary.clone()),
                });
            },
        );

        if is_canceled() {
            return Err("GOVERNANCE_CANCELED".to_owned());
        }

        // Track 1 dual-track extension: run human-trusted custom check rules for this tier
        // and fold them natively into checks, coverage, and verdict.
        let runnable_custom = select_runnable_custom_rules(data_root, project_id, worktree, tier);
        if !runnable_custom.is_empty() {
            let base_done = outcome.checks.len();
            let grand_total = base_done + runnable_custom.len();
            for (idx, rule) in runnable_custom.iter().enumerate() {
                if is_canceled() {
                    return Err("GOVERNANCE_CANCELED".to_owned());
                }
                let cid = format!("custom:{}", rule.id);
                emit(GovernanceProgressEvent {
                    project_id: project_id.to_owned(),
                    worktree_id: worktree_id.to_owned(),
                    tier,
                    phase: "start".to_owned(),
                    check_id: Some(cid.clone()),
                    check_name: Some(rule.name.clone()),
                    status: None,
                    completed: base_done + idx,
                    total: grand_total,
                    duration_ms: None,
                    summary: Some(format!("正在运行自定义检查：{}", rule.name)),
                });
                let res = run_custom_check_rule(worktree, rule, &is_canceled);
                if is_canceled() {
                    return Err("GOVERNANCE_CANCELED".to_owned());
                }
                emit(GovernanceProgressEvent {
                    project_id: project_id.to_owned(),
                    worktree_id: worktree_id.to_owned(),
                    tier,
                    phase: "finish".to_owned(),
                    check_id: Some(cid),
                    check_name: Some(rule.name.clone()),
                    status: Some(res.status),
                    completed: base_done + idx + 1,
                    total: grand_total,
                    duration_ms: Some(res.duration_ms),
                    summary: Some(res.summary.clone()),
                });
                outcome.checks.push(res);
            }
            let (cov, overall, label, prompt) = rebuild_outcome_summary(
                tier,
                &changes,
                &policy,
                contract.as_ref(),
                &doctor,
                &outcome.checks,
                &outcome.protected_violations,
            );
            outcome.coverage = cov;
            outcome.overall_status = overall;
            outcome.verdict_label = label;
            outcome.fix_prompt = prompt;
        }

        emit(GovernanceProgressEvent {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            tier,
            phase: "finalize".to_owned(),
            check_id: None,
            check_name: Some("写入证据账本".to_owned()),
            status: None,
            completed: outcome.checks.len(),
            total: outcome.checks.len().max(1),
            duration_ms: None,
            summary: Some(outcome.verdict_label.clone()),
        });

        let entry = EvidenceLedgerEntry {
            run_id,
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            worktree_path: project_workspace::display_path(worktree),
            branch: changes.branch,
            head_sha: changes.head_sha,
            dirty_fingerprint: changes.dirty_fingerprint,
            contract_id: contract.as_ref().map(|c| c.task_id.clone()),
            contract_digest: contract.as_ref().map(|c| c.contract_digest.clone()),
            tier,
            overall_status: outcome.overall_status,
            verdict_label: outcome.verdict_label,
            coverage: outcome.coverage,
            protected_violations: outcome.protected_violations,
            checks: outcome.checks,
            fix_prompt: outcome.fix_prompt,
            started_at,
            finished_at: now_iso(),
            duration_ms: timer.elapsed().as_millis() as u64,
            single_check_only: false,
        };
        if let Ok(_guard) = self.ledger_lock.lock() {
            let _ = append_ledger(data_root, project_id, entry.clone());
        }
        Ok((entry, doctor))
    }

    pub fn run_single_check(
        &self,
        data_root: &Path,
        project_id: &str,
        worktree_id: &str,
        worktree: &Path,
        check_id: &str,
    ) -> Result<EvidenceLedgerEntry, String> {
        let tier = check_tier_for_id(check_id);
        let key = (project_id.to_owned(), worktree_id.to_owned());
        let token = Arc::new(AtomicBool::new(false));
        {
            let mut map = self
                .active_runs
                .lock()
                .map_err(|_| "GOVERNANCE_LOCK_POISONED".to_owned())?;
            if let Some(prev) = map.insert(key.clone(), token.clone()) {
                prev.store(true, Ordering::Release);
            }
        }
        let _cleanup = ActiveRunGuard {
            map: &self.active_runs,
            key: key.clone(),
            token: token.clone(),
        };

        let is_canceled = || token.load(Ordering::Acquire);
        let sem = if tier.is_heavy() {
            &self.heavy_sem
        } else {
            &self.light_sem
        };
        let Some(_permit) = sem.acquire(&is_canceled) else {
            return Err("GOVERNANCE_CANCELED".to_owned());
        };

        let started_at = now_iso();
        let timer = Instant::now();
        let doctor = inspect_toolchain_doctor(project_id, worktree);
        let policy = load_policy_effective(data_root, project_id, worktree);
        let trusted = is_workspace_trusted(data_root, project_id, worktree);
        let contract = load_contract(data_root, project_id, worktree_id);
        let approvals = load_approvals(data_root, project_id);
        let ignored_tools = load_ignored_tools(data_root, project_id);
        let changes = collect_worktree_changes(
            worktree,
            contract.as_ref().and_then(|c| c.base_sha.as_deref()),
        );
        sync_git_approval_mirror(worktree, worktree_id, &approvals);

        let visual_policy = crate::ui_audit::load_visual_gate_policy(data_root, project_id);
        let (check_res, maybe_violations) = if let Some(rule_id) = check_id.strip_prefix("custom:") {
            let custom = load_custom_check_rules(data_root, project_id, worktree)
                .into_iter()
                .find(|r| r.id == rule_id);
            match custom {
                Some(rule) => (run_custom_check_rule(worktree, &rule, &is_canceled), None),
                None => (
                    CheckRunResult {
                        id: check_id.to_owned(),
                        name: rule_id.to_owned(),
                        layer: GovernanceLayer::L2,
                        tier,
                        status: GateStatus::NotRun,
                        failure_kind: None,
                        exit_code: None,
                        duration_ms: 0,
                        summary: format!("未找到自定义检查规则：{rule_id}"),
                        diagnostics: Vec::new(),
                        command_preview: None,
                        raw_output: None,
                        truncated: false,
                    },
                    None,
                ),
            }
        } else {
            execute_single_check(
                worktree,
                worktree_id,
                check_id,
                tier,
                &changes,
                &policy,
                &visual_policy,
                contract.as_ref(),
                &approvals,
                &doctor,
                trusted,
                &is_canceled,
            )?
        };
        if is_canceled() {
            return Err("GOVERNANCE_CANCELED".to_owned());
        }

        let seq = RUN_ID_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0u128, |d| d.as_nanos());
        let mut h = Sha256::new();
        h.update(project_id.as_bytes());
        h.update(worktree_id.as_bytes());
        h.update(check_id.as_bytes());
        h.update(started_at.as_bytes());
        h.update(nanos.to_le_bytes());
        h.update(seq.to_le_bytes());
        let run_id = format!("run-{}", &format!("{:x}", h.finalize())[..12]);

        let prev_latest = load_ledger(data_root, project_id)
            .into_iter()
            .find(|r| r.worktree_id == worktree_id);

        let (base_tier, mut checks) = match prev_latest {
            Some(prev) => (prev.tier, prev.checks),
            None => (tier, Vec::new()),
        };

        if let Some(slot) = checks.iter_mut().find(|c| c.id == check_res.id) {
            *slot = check_res;
        } else {
            checks.push(check_res);
        }
        apply_ignored_tools_filter(&mut checks, &ignored_tools, Some(check_id));

        let violations = if let Some(v) = maybe_violations {
            v
        } else {
            let (prot_check, live_v) = run_protected_paths_check(
                worktree,
                worktree_id,
                &changes,
                &policy,
                contract.as_ref(),
                &approvals,
            );
            if let Some(slot) = checks.iter_mut().find(|c| c.id == "protected-paths") {
                *slot = prot_check;
            }
            live_v
        };

        let effective_tier = if tier == GateTier::Full || base_tier == GateTier::Full {
            GateTier::Full
        } else if tier == GateTier::PreCommit || base_tier == GateTier::PreCommit {
            GateTier::PreCommit
        } else {
            GateTier::Quick
        };

        let (coverage, overall_status, verdict_label, fix_prompt) = rebuild_outcome_summary(
            effective_tier,
            &changes,
            &policy,
            contract.as_ref(),
            &doctor,
            &checks,
            &violations,
        );

        let entry = EvidenceLedgerEntry {
            run_id,
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            worktree_path: project_workspace::display_path(worktree),
            branch: changes.branch,
            head_sha: changes.head_sha,
            dirty_fingerprint: changes.dirty_fingerprint,
            contract_id: contract.as_ref().map(|c| c.task_id.clone()),
            contract_digest: contract.as_ref().map(|c| c.contract_digest.clone()),
            tier: effective_tier,
            overall_status,
            verdict_label,
            coverage,
            protected_violations: violations,
            checks,
            fix_prompt,
            started_at,
            finished_at: now_iso(),
            duration_ms: timer.elapsed().as_millis() as u64,
            single_check_only: true,
        };
        if let Ok(_guard) = self.ledger_lock.lock() {
            let _ = append_ledger(data_root, project_id, entry.clone());
        }
        Ok(entry)
    }
}

struct ActiveRunGuard<'a> {
    map: &'a Mutex<HashMap<(String, String), Arc<AtomicBool>>>,
    key: (String, String),
    token: Arc<AtomicBool>,
}

impl Drop for ActiveRunGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock() {
            let matches_self = guard
                .get(&self.key)
                .is_some_and(|cur| Arc::ptr_eq(cur, &self.token));
            if matches_self {
                guard.remove(&self.key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::set_tool_ignored;

    fn sample_check(id: &str, status: GateStatus) -> CheckRunResult {
        CheckRunResult {
            id: id.to_owned(),
            name: id.to_owned(),
            layer: GovernanceLayer::L5,
            tier: GateTier::Quick,
            status,
            failure_kind: None,
            exit_code: if status == GateStatus::Pass { Some(0) } else { None },
            duration_ms: 1,
            summary: "ok".to_owned(),
            diagnostics: Vec::new(),
            command_preview: None,
            raw_output: None,
            truncated: false,
        }
    }

    #[test]
    fn inspect_state_filters_ignored_not_run_checks_and_restores_on_unignore() {
        let tmp = std::env::temp_dir().join(format!(
            "helm-gov-sched-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let data_root = tmp.join("data");
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&data_root).unwrap();
        std::fs::create_dir_all(&repo).unwrap();

        let checks = vec![
            sample_check("protected-paths", GateStatus::Pass),
            sample_check("builtin-cycle-scan", GateStatus::Pass),
            sample_check("gitleaks", GateStatus::NotRun),
            sample_check("deslop-please", GateStatus::NotRun),
        ];
        let entry = EvidenceLedgerEntry {
            run_id: "run-test-1".to_owned(),
            project_id: "proj-1".to_owned(),
            worktree_id: "wt-1".to_owned(),
            worktree_path: project_workspace::display_path(&repo),
            branch: None,
            head_sha: None,
            dirty_fingerprint: "clean".to_owned(),
            contract_id: None,
            contract_digest: None,
            tier: GateTier::Quick,
            overall_status: OverallStatus::Partial,
            verdict_label: "部分检查通过（2/4 · 2 项缺工具未检）".to_owned(),
            coverage: CoverageSummary {
                executed: 2,
                applicable: 4,
                missing: 2,
                passed: 2,
                failed: 0,
                env_blocked: 0,
                blocked: 0,
                coverage_pct: 50,
            },
            protected_violations: Vec::new(),
            checks,
            fix_prompt: String::new(),
            started_at: now_iso(),
            finished_at: now_iso(),
            duration_ms: 10,
            single_check_only: false,
        };
        append_ledger(&data_root, "proj-1", entry).unwrap();

        let scheduler = GovernanceScheduler::default();
        // Ignoring gitleaks + deslop-please immediately updates derived coverage without inflating passed.
        set_tool_ignored(&data_root, "proj-1", "gitleaks", true).unwrap();
        set_tool_ignored(&data_root, "proj-1", "deslop-please", true).unwrap();
        let after_ignore = scheduler.inspect_state(&data_root, "proj-1", "wt-1", &repo);
        let run = after_ignore.latest_run.expect("latest_run present");
        assert_eq!(run.coverage.passed, 2);
        assert_eq!(run.coverage.missing, 0);
        assert_eq!(run.coverage.applicable, 2);
        assert_eq!(run.checks.len(), 2);

        // Un-ignoring restores missing entry from ledger cleanly without inflating passed.
        set_tool_ignored(&data_root, "proj-1", "gitleaks", false).unwrap();
        let after_restore = scheduler.inspect_state(&data_root, "proj-1", "wt-1", &repo);
        let run2 = after_restore.latest_run.expect("latest_run present");
        assert_eq!(run2.coverage.passed, 2);
        assert_eq!(run2.coverage.missing, 1);
        assert_eq!(run2.coverage.applicable, 3);

        // Helper preserves explicitly rerun check_id and never strips Pass/Fail checks.
        let mut mixed = vec![
            sample_check("eslint", GateStatus::Fail),
            sample_check("gitleaks", GateStatus::NotRun),
            sample_check("deslop-please", GateStatus::NotRun),
        ];
        let ignored = vec!["eslint".to_owned(), "gitleaks".to_owned(), "deslop-please".to_owned()];
        assert!(apply_ignored_tools_filter(&mut mixed, &ignored, Some("gitleaks")));
        assert_eq!(mixed.len(), 2);
        assert!(mixed.iter().any(|c| c.id == "eslint"));
        assert!(mixed.iter().any(|c| c.id == "gitleaks"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
