//! Concurrency & resource backpressure scheduler:
//! - Cancels any older in-flight check on the same `(project_id, worktree_id)` via Win32 Job Object.
//! - Limits light static gates to concurrency 2 and heavy compile/test gates to strictly serial 1.
//! - Blocks heavy runs early when free RAM (< 1024 MiB) or free disk (< 2048 MiB) is unsafe.

use crate::adapters::execute_tier_checks;
use crate::budget::{evaluate_circuit_breaker, load_budget_policy};
use crate::contract::{append_ledger, load_contract, load_ledger};
use crate::doctor::inspect_toolchain_doctor;
use crate::hooks::inspect_hooks_status;
use crate::models::{
    now_iso, CheckRunResult, CoverageSummary, EvidenceLedgerEntry, GateStatus, GateTier,
    GovernanceLayer, OverallStatus, ProjectGovernanceState,
};
use crate::policy::{collect_worktree_changes, evaluate_violations, load_policy};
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
        let policy = load_policy(worktree);
        let contract = load_contract(data_root, project_id, worktree_id);
        let changes = collect_worktree_changes(
            worktree,
            contract.as_ref().and_then(|c| c.base_sha.as_deref()),
        );
        let live_violations = evaluate_violations(&changes.changed_files, &policy, contract.as_ref());
        let recent_runs: Vec<EvidenceLedgerEntry> = load_ledger(data_root, project_id)
            .into_iter()
            .filter(|r| r.worktree_id == worktree_id)
            .collect();
        let latest_run = recent_runs.first().cloned();
        let latest_matches_head = latest_run.as_ref().is_some_and(|run| {
            run.head_sha == changes.head_sha && run.dirty_fingerprint == changes.dirty_fingerprint
        });
        let running = self.is_running(project_id, worktree_id);
        let hooks = inspect_hooks_status(worktree);
        let budget_policy = load_budget_policy(data_root, project_id);
        let circuit_breaker = evaluate_circuit_breaker(&recent_runs, worktree_id, &budget_policy);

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
            latest_run,
            recent_runs,
            latest_matches_head,
            running,
            hooks,
            budget_policy,
            circuit_breaker,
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
        let policy = load_policy(worktree);
        let contract = load_contract(data_root, project_id, worktree_id);
        let changes = collect_worktree_changes(
            worktree,
            contract.as_ref().and_then(|c| c.base_sha.as_deref()),
        );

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
                    exit_code: None,
                    duration_ms: 0,
                    summary: reason.clone(),
                    diagnostics: Vec::new(),
                    command_preview: None,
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
                        blocked: 1,
                        coverage_pct: 100,
                    },
                    protected_violations: Vec::new(),
                    checks: vec![blocked_check],
                    fix_prompt: reason,
                    started_at,
                    finished_at: now_iso(),
                    duration_ms: timer.elapsed().as_millis() as u64,
                };
                if let Ok(_guard) = self.ledger_lock.lock() {
                    let _ = append_ledger(data_root, project_id, entry.clone());
                }
                return Ok(entry);
            }
        }

        let outcome = execute_tier_checks(
            worktree,
            tier,
            &changes,
            &policy,
            contract.as_ref(),
            &doctor,
            &is_canceled,
        );

        if is_canceled() {
            return Err("GOVERNANCE_CANCELED".to_owned());
        }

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
