//! Single Source of Derived Status for multi-agent worktree seats, PR readiness,
//! and the cross-project 4-lane Action Board.
//!
//! Never persists brittle UI lane columns in SQLite; every status dot, reason label,
//! target tab, and Action Board lane is deterministically derived from raw Git,
//! Governance, Contract Overlap, PR/CI, and Session Attribution facts.

use super::state_db::{PrCheckRecord, PrFactRecord, PrReviewThreadRecord};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreePrimaryStatus {
    Working,
    NeedsYou,
    InReview,
    Ready,
    MergedCleanup,
    Idle,
}

impl WorktreePrimaryStatus {
    pub fn board_lane(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::NeedsYou => "needs_you",
            Self::InReview => "in_review",
            Self::Ready | Self::MergedCleanup => "ready",
            Self::Idle => "idle",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct WorktreeDerivationInput {
    pub project_id: String,
    pub project_name: String,
    pub worktree_id: String,
    pub worktree_name: String,
    pub worktree_path: String,
    pub branch: Option<String>,
    pub is_main: bool,
    pub dirty_count: usize,
    pub ahead: usize,
    pub behind: usize,
    pub file_conflict_count: usize,
    pub scope_overlap_count: usize,
    pub task_title: Option<String>,
    pub allowed_paths: Vec<String>,
    pub governance_status: Option<String>, // pass / partial / fail / blocked / not_run
    pub governance_failed_count: usize,
    pub governance_tripped: bool,
    pub pr: Option<PrFactRecord>,
    pub pr_checks: Vec<PrCheckRecord>,
    pub pr_threads: Vec<PrReviewThreadRecord>,
    pub primary_agent: Option<String>,
    pub active_agents: Vec<String>,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DerivedWorktreeSeat {
    pub project_id: String,
    pub project_name: String,
    pub worktree_id: String,
    pub worktree_name: String,
    pub worktree_path: String,
    pub branch: Option<String>,
    pub is_main: bool,
    pub status: WorktreePrimaryStatus,
    pub board_lane: String,
    pub status_label: String,
    pub status_detail: String,
    pub target_tab: String, // git / governance / github / storage
    pub task_title: Option<String>,
    pub allowed_paths: Vec<String>,
    pub primary_agent: Option<String>,
    pub active_agents: Vec<String>,
    pub pr_number: Option<u64>,
    pub pr_state: Option<String>,
    pub pr_url: Option<String>,
    pub ci_failed_count: usize,
    pub ci_pending_count: usize,
    pub ci_passed_count: usize,
    pub unresolved_review_count: usize,
    pub conflict_count: usize,
    pub scope_overlap_count: usize,
    pub dirty_count: usize,
    pub ahead: usize,
    pub behind: usize,
    pub governance_status: Option<String>,
    pub governance_tripped: bool,
    pub cleanup_ready: bool,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
    pub updated_at: String,
}

pub fn count_pr_checks(checks: &[PrCheckRecord]) -> (usize, usize, usize) {
    let mut failed = 0usize;
    let mut pending = 0usize;
    let mut passed = 0usize;
    for ck in checks {
        let conc = ck.conclusion.to_ascii_uppercase();
        let st = ck.status.to_ascii_uppercase();
        if matches!(
            conc.as_str(),
            "FAILURE" | "ERROR" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) {
            failed += 1;
        } else if matches!(st.as_str(), "QUEUED" | "IN_PROGRESS" | "PENDING" | "WAITING")
            || (st != "COMPLETED" && conc.is_empty())
        {
            pending += 1;
        } else if matches!(conc.as_str(), "SUCCESS") {
            passed += 1;
        }
        // Honest check semantics: NEUTRAL / SKIPPED checks are never counted as passed.
    }
    (failed, pending, passed)
}

pub fn derive_worktree_seat(input: WorktreeDerivationInput) -> DerivedWorktreeSeat {
    let (ci_failed, ci_pending, ci_passed) = count_pr_checks(&input.pr_checks);
    let unresolved_reviews = input
        .pr_threads
        .iter()
        .filter(|t| !t.is_resolved && !t.is_outdated)
        .count();

    let pr_number = input.pr.as_ref().map(|p| p.number);
    let pr_state = input.pr.as_ref().map(|p| p.state.clone());
    let pr_url = input.pr.as_ref().map(|p| p.url.clone());

    let pr_is_merged = input
        .pr
        .as_ref()
        .is_some_and(|p| p.state.eq_ignore_ascii_case("MERGED"));
    let pr_is_open = input
        .pr
        .as_ref()
        .is_some_and(|p| p.state.eq_ignore_ascii_case("OPEN"));
    let pr_is_draft = input.pr.as_ref().is_some_and(|p| p.is_draft);
    let pr_conflicting = input
        .pr
        .as_ref()
        .is_some_and(|p| p.mergeable.eq_ignore_ascii_case("CONFLICTING"));
    let pr_changes_requested = input
        .pr
        .as_ref()
        .is_some_and(|p| p.review_decision.eq_ignore_ascii_case("CHANGES_REQUESTED"));
    let pr_approved = input
        .pr
        .as_ref()
        .is_some_and(|p| p.review_decision.eq_ignore_ascii_case("APPROVED"));
    let pr_clean_merge = input.pr.as_ref().is_some_and(|p| {
        p.mergeable.eq_ignore_ascii_case("MERGEABLE")
            && matches!(
                p.merge_state_status.to_ascii_uppercase().as_str(),
                "CLEAN" | "HAS_HOOKS"
            )
    });

    let gov_blocked = matches!(
        input.governance_status.as_deref(),
        Some("blocked" | "fail")
    );
    let gov_passed = matches!(input.governance_status.as_deref(), Some("pass"));

    let (status, status_label, status_detail, target_tab, cleanup_ready) =
        if pr_is_merged && !input.is_main {
            let num = pr_number.unwrap_or(0);
            (
                WorktreePrimaryStatus::MergedCleanup,
                format!("#{num} 已合并 · 可清理"),
                "关联 PR 已合并，可安全清理工作树与构建产物".to_owned(),
                "storage".to_owned(),
                true,
            )
        } else if input.file_conflict_count > 0 {
            (
                WorktreePrimaryStatus::NeedsYou,
                format!("{} 处文件冲突", input.file_conflict_count),
                "多个工作树同时触碰相同文件或存在未解决合并冲突".to_owned(),
                "git".to_owned(),
                false,
            )
        } else if input.governance_tripped {
            (
                WorktreePrimaryStatus::NeedsYou,
                "门禁触发软熔断".to_owned(),
                "连续失败或费用达到护栏阈值，需人工介入排查".to_owned(),
                "governance".to_owned(),
                false,
            )
        } else if gov_blocked {
            let detail = if input.governance_failed_count > 0 {
                format!("本地质量门禁发现 {} 项阻塞问题", input.governance_failed_count)
            } else {
                "本地质量门禁未通过或触发受保护路径边界".to_owned()
            };
            (
                WorktreePrimaryStatus::NeedsYou,
                "门禁阻塞".to_owned(),
                detail,
                "governance".to_owned(),
                false,
            )
        } else if pr_is_open && ci_failed > 0 {
            let num = pr_number.unwrap_or(0);
            (
                WorktreePrimaryStatus::NeedsYou,
                format!("#{num} · CI {ci_failed} 失败"),
                format!("PR #{num} 有 {ci_failed} 项远端 CI 检查失败"),
                "github".to_owned(),
                false,
            )
        } else if pr_is_open && pr_conflicting {
            let num = pr_number.unwrap_or(0);
            (
                WorktreePrimaryStatus::NeedsYou,
                format!("#{num} · 分支冲突"),
                format!("PR #{num} 与基准分支存在合并冲突"),
                "github".to_owned(),
                false,
            )
        } else if pr_is_open && (unresolved_reviews > 0 || pr_changes_requested) {
            let num = pr_number.unwrap_or(0);
            let label = if unresolved_reviews > 0 {
                format!("#{num} · {unresolved_reviews} 条待回复")
            } else {
                format!("#{num} · 请求修改")
            };
            (
                WorktreePrimaryStatus::NeedsYou,
                label,
                format!("PR #{num} 有待处理的审查意见"),
                "github".to_owned(),
                false,
            )
        } else if input.scope_overlap_count > 0 {
            (
                WorktreePrimaryStatus::NeedsYou,
                format!("目录范围重叠 ({})", input.scope_overlap_count),
                "任务合同允许目录与其他并行工作树存在交集".to_owned(),
                "git".to_owned(),
                false,
            )
        } else if pr_is_open {
            let num = pr_number.unwrap_or(0);
            if pr_is_draft {
                (
                    WorktreePrimaryStatus::Working,
                    format!("草稿 #{num}"),
                    "草稿 PR 开发进行中".to_owned(),
                    "github".to_owned(),
                    false,
                )
            } else if ci_pending > 0 {
                (
                    WorktreePrimaryStatus::InReview,
                    format!("#{num} · CI 运行中"),
                    format!("{ci_pending} 项远端检查正在执行"),
                    "github".to_owned(),
                    false,
                )
            } else if pr_approved || (pr_clean_merge && ci_passed > 0) {
                let label = if pr_approved {
                    format!("#{num} · 已批准可合并")
                } else {
                    format!("#{num} · 检查通过")
                };
                (
                    WorktreePrimaryStatus::Ready,
                    label,
                    "无阻塞检查与未解决审查，可合并".to_owned(),
                    "github".to_owned(),
                    false,
                )
            } else {
                (
                    WorktreePrimaryStatus::InReview,
                    format!("#{num} · 等待审查"),
                    "等待评审意见或审批通过".to_owned(),
                    "github".to_owned(),
                    false,
                )
            }
        } else if gov_passed && input.dirty_count == 0 && input.ahead > 0 && !input.is_main {
            (
                WorktreePrimaryStatus::Ready,
                format!("领先 {} 提交 · 可提 PR", input.ahead),
                "本地工作区干净且门禁已通过".to_owned(),
                "git".to_owned(),
                false,
            )
        } else if input.dirty_count > 0 || input.ahead > 0 || input.task_title.is_some() || !input.is_main {
            let label = if input.dirty_count > 0 {
                format!("{} 处未提交改动", input.dirty_count)
            } else if input.ahead > 0 {
                format!("领先 {} 提交", input.ahead)
            } else if input.task_title.is_some() {
                "任务契约进行中".to_owned()
            } else {
                "独立工作树待命".to_owned()
            };
            (
                WorktreePrimaryStatus::Working,
                label,
                "并行开发进行中".to_owned(),
                "git".to_owned(),
                false,
            )
        } else {
            (
                WorktreePrimaryStatus::Idle,
                "主工作区干净".to_owned(),
                "当前无未提交改动、待审 PR 或门禁阻塞".to_owned(),
                "git".to_owned(),
                false,
            )
        };

    DerivedWorktreeSeat {
        project_id: input.project_id,
        project_name: input.project_name,
        worktree_id: input.worktree_id,
        worktree_name: input.worktree_name,
        worktree_path: input.worktree_path,
        branch: input.branch,
        is_main: input.is_main,
        board_lane: status.board_lane().to_owned(),
        status,
        status_label,
        status_detail,
        target_tab,
        task_title: input.task_title,
        allowed_paths: input.allowed_paths,
        primary_agent: input.primary_agent,
        active_agents: input.active_agents,
        pr_number,
        pr_state,
        pr_url,
        ci_failed_count: ci_failed,
        ci_pending_count: ci_pending,
        ci_passed_count: ci_passed,
        unresolved_review_count: unresolved_reviews,
        conflict_count: input.file_conflict_count,
        scope_overlap_count: input.scope_overlap_count,
        dirty_count: input.dirty_count,
        ahead: input.ahead,
        behind: input.behind,
        governance_status: input.governance_status,
        governance_tripped: input.governance_tripped,
        cleanup_ready,
        total_tokens: input.total_tokens,
        estimated_cost_usd: input.estimated_cost_usd,
        updated_at: input.updated_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_pr(state: &str) -> PrFactRecord {
        PrFactRecord {
            repo_full_name: "org/helm".to_owned(),
            number: 481,
            project_id: "p1".to_owned(),
            title: "Test PR".to_owned(),
            state: state.to_owned(),
            is_draft: false,
            author: "dev".to_owned(),
            head_ref: "feat/x".to_owned(),
            base_ref: "main".to_owned(),
            head_sha: "abc1234".to_owned(),
            review_decision: "NONE".to_owned(),
            mergeable: "MERGEABLE".to_owned(),
            merge_state_status: "CLEAN".to_owned(),
            additions: 10,
            deletions: 2,
            url: "https://github.com/org/helm/pull/481".to_owned(),
            body: String::new(),
            semantic_hash: "h".to_owned(),
            created_at: String::new(),
            updated_at: String::new(),
            synced_at: String::new(),
        }
    }

    #[test]
    fn derives_full_status_priority_matrix_deterministically() {
        // 1. Merged non-main worktree -> MergedCleanup (board lane: ready)
        let merged = derive_worktree_seat(WorktreeDerivationInput {
            is_main: false,
            pr: Some(base_pr("MERGED")),
            ..Default::default()
        });
        assert_eq!(merged.status, WorktreePrimaryStatus::MergedCleanup);
        assert!(merged.cleanup_ready);
        assert_eq!(merged.board_lane, "ready");

        // 2. File conflict -> NeedsYou -> git tab
        let conflict = derive_worktree_seat(WorktreeDerivationInput {
            file_conflict_count: 2,
            pr: Some(base_pr("OPEN")),
            ..Default::default()
        });
        assert_eq!(conflict.status, WorktreePrimaryStatus::NeedsYou);
        assert_eq!(conflict.target_tab, "git");

        // 3. Governance blocked -> NeedsYou -> governance tab
        let gov = derive_worktree_seat(WorktreeDerivationInput {
            governance_status: Some("blocked".to_owned()),
            governance_failed_count: 1,
            ..Default::default()
        });
        assert_eq!(gov.status, WorktreePrimaryStatus::NeedsYou);
        assert_eq!(gov.target_tab, "governance");

        // 4. Open PR with CI failure -> NeedsYou -> github tab
        let ci_fail = derive_worktree_seat(WorktreeDerivationInput {
            pr: Some(base_pr("OPEN")),
            pr_checks: vec![PrCheckRecord {
                repo_full_name: "org/helm".to_owned(),
                pr_number: 481,
                name: "rust-test".to_owned(),
                head_sha: "abc1234".to_owned(),
                status: "COMPLETED".to_owned(),
                conclusion: "FAILURE".to_owned(),
                details_url: String::new(),
                summary: "failed".to_owned(),
                started_at: String::new(),
                completed_at: String::new(),
            }],
            ..Default::default()
        });
        assert_eq!(ci_fail.status, WorktreePrimaryStatus::NeedsYou);
        assert_eq!(ci_fail.ci_failed_count, 1);
        assert_eq!(ci_fail.target_tab, "github");

        // 5. Open PR with unresolved review thread -> NeedsYou
        let rev = derive_worktree_seat(WorktreeDerivationInput {
            pr: Some(base_pr("OPEN")),
            pr_threads: vec![PrReviewThreadRecord {
                repo_full_name: "org/helm".to_owned(),
                pr_number: 481,
                thread_id: "t1".to_owned(),
                path: "src/a.rs".to_owned(),
                line: Some(12),
                author: "bob".to_owned(),
                body: "fix".to_owned(),
                is_resolved: false,
                is_outdated: false,
                url: String::new(),
                created_at: String::new(),
                updated_at: String::new(),
            }],
            ..Default::default()
        });
        assert_eq!(rev.status, WorktreePrimaryStatus::NeedsYou);
        assert_eq!(rev.unresolved_review_count, 1);

        // 6. Open PR approved + CI passed -> Ready
        let mut approved_pr = base_pr("OPEN");
        approved_pr.review_decision = "APPROVED".to_owned();
        let ready = derive_worktree_seat(WorktreeDerivationInput {
            pr: Some(approved_pr),
            pr_checks: vec![PrCheckRecord {
                repo_full_name: "org/helm".to_owned(),
                pr_number: 481,
                name: "rust-test".to_owned(),
                head_sha: "abc1234".to_owned(),
                status: "COMPLETED".to_owned(),
                conclusion: "SUCCESS".to_owned(),
                details_url: String::new(),
                summary: String::new(),
                started_at: String::new(),
                completed_at: String::new(),
            }],
            ..Default::default()
        });
        assert_eq!(ready.status, WorktreePrimaryStatus::Ready);
        assert_eq!(ready.board_lane, "ready");

        // 7. Open PR with pending CI -> InReview
        let pending = derive_worktree_seat(WorktreeDerivationInput {
            pr: Some(base_pr("OPEN")),
            pr_checks: vec![PrCheckRecord {
                repo_full_name: "org/helm".to_owned(),
                pr_number: 481,
                name: "build".to_owned(),
                head_sha: "abc1234".to_owned(),
                status: "IN_PROGRESS".to_owned(),
                conclusion: String::new(),
                details_url: String::new(),
                summary: String::new(),
                started_at: String::new(),
                completed_at: String::new(),
            }],
            ..Default::default()
        });
        assert_eq!(pending.status, WorktreePrimaryStatus::InReview);
        assert_eq!(pending.ci_pending_count, 1);

        // 8. Scope overlap warning without PR -> NeedsYou
        let overlap = derive_worktree_seat(WorktreeDerivationInput {
            scope_overlap_count: 1,
            ..Default::default()
        });
        assert_eq!(overlap.status, WorktreePrimaryStatus::NeedsYou);
        assert_eq!(overlap.target_tab, "git");

        // 9. Clean main worktree with zero dirty/ahead/PR/task -> Idle (not dumped into Working lane)
        let idle = derive_worktree_seat(WorktreeDerivationInput {
            is_main: true,
            ..Default::default()
        });
        assert_eq!(idle.status, WorktreePrimaryStatus::Idle);
        assert_eq!(idle.board_lane, "idle");
    }
}
