//! Independent Producer / Reviewer loop state machine & atomic persistence
//! (synthesizing `review-loop-fast/frontend/backend/release` + `template-advanced` Run Guard).

use crate::models::{
    now_iso, DomAuditMetrics, FindingStatus, FixReceiptItem, MeshActivityEvent, ReviewCounts,
    ReviewFinding, ReviewProfile, ReviewRound, ReviewSession, ReviewSessionStatus, ReviewSeverity,
    ReviewSignoffRecord, SignoffVerdict,
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_SESSIONS_PER_PROJECT: usize = 24;
const MAX_ACTIVITY_EVENTS: usize = 80;
static ID_SEQ: AtomicU64 = AtomicU64::new(1);

fn safe_segment(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 80
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        || trimmed.contains("..")
    {
        return Err("MESH_ID_INVALID".to_owned());
    }
    Ok(trimmed.to_owned())
}

fn mesh_root(data_root: &Path) -> PathBuf {
    data_root.join("mesh")
}

fn project_sessions_path(data_root: &Path, project_id: &str) -> Result<PathBuf, String> {
    let seg = safe_segment(project_id)?;
    Ok(mesh_root(data_root).join(seg).join("review_sessions.json"))
}

pub fn activity_log_path(data_root: &Path) -> PathBuf {
    mesh_root(data_root).join("last-activity.json")
}

fn atomic_write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "MESH_DIR_FAILED".to_owned())?;
    }
    let body = serde_json::to_vec_pretty(value).map_err(|_| "MESH_ENCODE_FAILED".to_owned())?;
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    fs::write(&tmp, &body).map_err(|_| "MESH_WRITE_FAILED".to_owned())?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|_| {
            let _ = fs::remove_file(&tmp);
            "MESH_RENAME_FAILED".to_owned()
        })?;
    }
    Ok(())
}

fn next_id(prefix: &str, seed: &str) -> String {
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0u128, |d| d.as_nanos());
    let mut h = Sha256::new();
    h.update(prefix.as_bytes());
    h.update(seed.as_bytes());
    h.update(nanos.to_le_bytes());
    h.update(seq.to_le_bytes());
    format!("{prefix}-{}", &format!("{:x}", h.finalize())[..10])
}

pub fn compute_counts(rounds: &[ReviewRound]) -> ReviewCounts {
    let Some(latest) = rounds.last() else {
        return ReviewCounts {
            p0: 0,
            p1: 0,
            p2: 0,
            p3: 0,
            open_blocking: 0,
            reopened: 0,
            regression: 0,
            verified_closed: 0,
        };
    };
    let mut c = ReviewCounts {
        p0: 0,
        p1: 0,
        p2: 0,
        p3: 0,
        open_blocking: 0,
        reopened: 0,
        regression: 0,
        verified_closed: 0,
    };
    for f in &latest.findings {
        let active = !matches!(f.status, FindingStatus::VerifiedClosed | FindingStatus::Wontfix);
        if f.status == FindingStatus::VerifiedClosed {
            c.verified_closed += 1;
        }
        if f.status == FindingStatus::Reopened {
            c.reopened += 1;
        }
        if f.is_regression && active {
            c.regression += 1;
        }
        if active {
            match f.severity {
                ReviewSeverity::P0 => {
                    c.p0 += 1;
                    c.open_blocking += 1;
                }
                ReviewSeverity::P1 => {
                    c.p1 += 1;
                    c.open_blocking += 1;
                }
                ReviewSeverity::P2 => c.p2 += 1,
                ReviewSeverity::P3 => c.p3 += 1,
            }
        }
    }
    c
}

pub fn load_project_sessions(data_root: &Path, project_id: &str) -> Vec<ReviewSession> {
    let Ok(path) = project_sessions_path(data_root, project_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<ReviewSession>>(&raw).unwrap_or_default()
}

pub fn load_all_sessions(data_root: &Path) -> Vec<ReviewSession> {
    let root = mesh_root(data_root);
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path().join("review_sessions.json");
        if p.is_file() {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(list) = serde_json::from_str::<Vec<ReviewSession>>(&raw) {
                    all.extend(list);
                }
            }
        }
    }
    all.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    all
}

fn save_project_sessions(
    data_root: &Path,
    project_id: &str,
    mut sessions: Vec<ReviewSession>,
) -> Result<(), String> {
    sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    sessions.truncate(MAX_SESSIONS_PER_PROJECT);
    let path = project_sessions_path(data_root, project_id)?;
    atomic_write_json(&path, &sessions)
}

pub fn record_activity(
    data_root: &Path,
    source: &str,
    agent: &str,
    action: &str,
    summary: &str,
    project_id: Option<&str>,
    session_id: Option<&str>,
    tone: Option<&str>,
) -> MeshActivityEvent {
    let ev = MeshActivityEvent {
        id: next_id("act", action),
        timestamp: now_iso(),
        source: source.to_owned(),
        agent: agent.to_owned(),
        action: action.to_owned(),
        summary: summary.to_owned(),
        project_id: project_id.map(str::to_owned),
        session_id: session_id.map(str::to_owned),
        tone: tone.map(str::to_owned),
    };
    let mut events = load_recent_activities(data_root);
    events.insert(0, ev.clone());
    events.truncate(MAX_ACTIVITY_EVENTS);
    let _ = atomic_write_json(&activity_log_path(data_root), &events);
    ev
}

pub fn load_recent_activities(data_root: &Path) -> Vec<MeshActivityEvent> {
    let Ok(raw) = fs::read_to_string(activity_log_path(data_root)) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<MeshActivityEvent>>(&raw).unwrap_or_default()
}

pub struct OpenReviewInput<'a> {
    pub project_id: &'a str,
    pub project_name: &'a str,
    pub worktree_id: &'a str,
    pub worktree_path: &'a str,
    pub branch: Option<&'a str>,
    pub profile: ReviewProfile,
    pub playbook_id: Option<&'a str>,
    pub title: Option<&'a str>,
    pub goal: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub subject_sha: Option<&'a str>,
    pub dirty_fingerprint: &'a str,
    pub actor: &'a str,
}

pub fn open_or_advance_round(
    data_root: &Path,
    input: OpenReviewInput<'_>,
) -> Result<ReviewSession, String> {
    let mut sessions = load_project_sessions(data_root, input.project_id);
    let now = now_iso();

    if let Some(sid) = input.session_id {
        if let Some(existing) = sessions.iter_mut().find(|s| s.session_id == sid) {
            if existing.status == ReviewSessionStatus::Cancelled {
                return Err("REVIEW_SESSION_CANCELLED".to_owned());
            }
            if existing.current_round >= existing.max_rounds {
                existing.status = ReviewSessionStatus::Escalated;
                existing.escalation_reason = Some(format!(
                    "已达到最大审查轮次上限（{}/{} 轮），触发轮次熔断，请人工裁决后续方向",
                    existing.current_round, existing.max_rounds
                ));
                existing.updated_at = now;
                let out = existing.clone();
                save_project_sessions(data_root, input.project_id, sessions)?;
                return Ok(out);
            }
            let next_round = existing.current_round + 1;
            existing.current_round = next_round;
            existing.status = if input.actor == "desktop" {
                ReviewSessionStatus::WaitingForAgent
            } else {
                ReviewSessionStatus::InProgress
            };
            existing.subject_sha = input.subject_sha.map(str::to_owned);
            existing.dirty_fingerprint = input.dirty_fingerprint.to_owned();
            existing.stale = false;
            existing.escalation_reason = None;
            existing.signoff = None;
            existing.updated_at = now.clone();
            existing.rounds.push(ReviewRound {
                round: next_round,
                opened_at: now,
                submitted_at: None,
                reviewer_agent: None,
                subject_sha: input.subject_sha.map(str::to_owned),
                dirty_fingerprint: input.dirty_fingerprint.to_owned(),
                findings: Vec::new(),
                verified_scope: Vec::new(),
                unverified_scope: Vec::new(),
                dom_audits: Vec::new(),
                screenshots: Vec::new(),
                receipts: Vec::new(),
                summary: None,
            });
            let out = existing.clone();
            save_project_sessions(data_root, input.project_id, sessions)?;
            record_activity(
                data_root,
                "mcp",
                input.actor,
                "review_open_round",
                &format!("开启 {} 第 {} 轮复验", out.title, next_round),
                Some(input.project_id),
                Some(&out.session_id),
                Some("neutral"),
            );
            return Ok(out);
        }
    }

    let playbook_id = input
        .playbook_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| input.profile.default_playbook_id())
        .to_owned();
    let title = input
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| input.profile.label())
        .to_owned();
    let goal = input
        .goal
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("按照 Helm 独立审查红线执行只读审计并输出客观证据账本")
        .to_owned();
    let session_id = next_id("rev", &format!("{}:{}", input.project_id, title));
    let max_rounds = input.profile.max_rounds();

    let session = ReviewSession {
        session_id: session_id.clone(),
        project_id: input.project_id.to_owned(),
        project_name: input.project_name.to_owned(),
        worktree_id: input.worktree_id.to_owned(),
        worktree_path: input.worktree_path.to_owned(),
        branch: input.branch.map(str::to_owned),
        profile: input.profile,
        playbook_id,
        title: title.clone(),
        goal,
        status: if input.actor == "desktop" {
            ReviewSessionStatus::WaitingForAgent
        } else {
            ReviewSessionStatus::InProgress
        },
        current_round: 1,
        max_rounds,
        subject_sha: input.subject_sha.map(str::to_owned),
        dirty_fingerprint: input.dirty_fingerprint.to_owned(),
        stale: false,
        escalation_reason: None,
        signoff: None,
        counts: ReviewCounts {
            p0: 0,
            p1: 0,
            p2: 0,
            p3: 0,
            open_blocking: 0,
            reopened: 0,
            regression: 0,
            verified_closed: 0,
        },
        rounds: vec![ReviewRound {
            round: 1,
            opened_at: now.clone(),
            submitted_at: None,
            reviewer_agent: None,
            subject_sha: input.subject_sha.map(str::to_owned),
            dirty_fingerprint: input.dirty_fingerprint.to_owned(),
            findings: Vec::new(),
            verified_scope: Vec::new(),
            unverified_scope: Vec::new(),
            dom_audits: Vec::new(),
            screenshots: Vec::new(),
            receipts: Vec::new(),
            summary: None,
        }],
        created_at: now.clone(),
        updated_at: now,
    };
    sessions.insert(0, session.clone());
    save_project_sessions(data_root, input.project_id, sessions)?;
    record_activity(
        data_root,
        if input.actor == "desktop" { "desktop" } else { "mcp" },
        input.actor,
        "review_open",
        &format!("发起「{title}」（{session_id}）"),
        Some(input.project_id),
        Some(&session_id),
        Some("neutral"),
    );
    Ok(session)
}

pub struct SubmitLedgerInput {
    pub project_id: String,
    pub session_id: String,
    pub reviewer_agent: String,
    pub findings: Vec<ReviewFinding>,
    pub verified_scope: Vec<String>,
    pub unverified_scope: Vec<String>,
    pub dom_audits: Vec<DomAuditMetrics>,
    pub screenshots: Vec<String>,
    pub summary: Option<String>,
}

pub fn submit_ledger(
    data_root: &Path,
    input: SubmitLedgerInput,
) -> Result<ReviewSession, String> {
    let mut sessions = load_project_sessions(data_root, &input.project_id);
    let session = sessions
        .iter_mut()
        .find(|s| s.session_id == input.session_id)
        .ok_or_else(|| "REVIEW_SESSION_NOT_FOUND".to_owned())?;
    if session.status == ReviewSessionStatus::Cancelled {
        return Err("REVIEW_SESSION_CANCELLED".to_owned());
    }

    // Track prior rounds' blocking finding IDs for Same-Defect Fuse (2 consecutive rounds unclosed).
    let prev_blocking_ids: HashSet<String> = session
        .rounds
        .iter()
        .rev()
        .skip(1)
        .take(1)
        .flat_map(|r| r.findings.iter())
        .filter(|f| {
            f.severity.is_blocking()
                && !matches!(f.status, FindingStatus::VerifiedClosed | FindingStatus::Wontfix)
        })
        .map(|f| f.id.clone())
        .collect();

    let now = now_iso();
    let mut same_defect_hit: Option<String> = None;
    let mut normalized_findings = input.findings;
    for f in &mut normalized_findings {
        let active_blocking = f.severity.is_blocking()
            && !matches!(f.status, FindingStatus::VerifiedClosed | FindingStatus::Wontfix);
        if active_blocking && prev_blocking_ids.contains(&f.id) {
            f.status = FindingStatus::Reopened;
            if same_defect_hit.is_none() {
                same_defect_hit = Some(format!("{} ({})", f.id, f.title));
            }
        }
    }

    if let Some(round) = session.rounds.last_mut() {
        round.submitted_at = Some(now.clone());
        round.reviewer_agent = Some(input.reviewer_agent.clone());
        round.findings = normalized_findings;
        round.verified_scope = input.verified_scope;
        round.unverified_scope = input.unverified_scope;
        round.dom_audits = input.dom_audits;
        round.screenshots = input.screenshots;
        round.summary = input.summary;
    }

    session.counts = compute_counts(&session.rounds);
    session.updated_at = now;

    // P3 items NEVER block; only P0 / P1 / reopened / active regressions block signoff.
    let has_blockers =
        session.counts.open_blocking > 0 || session.counts.reopened > 0 || session.counts.regression > 0;
    if let Some(defect) = same_defect_hit {
        session.status = ReviewSessionStatus::Escalated;
        session.escalation_reason = Some(format!(
            "触发同缺陷熔断（Same-Defect Fuse）：阻塞项 {defect} 连续 2 轮未闭环，请人工确认根因策略"
        ));
    } else if has_blockers && session.current_round >= session.max_rounds {
        session.status = ReviewSessionStatus::Escalated;
        session.escalation_reason = Some(format!(
            "已达第 {}/{} 轮上限仍有 {} 项阻塞问题，触发轮次熔断请人工介入",
            session.current_round, session.max_rounds, session.counts.open_blocking
        ));
    } else if has_blockers {
        session.status = ReviewSessionStatus::AwaitingFix;
    } else {
        session.status = ReviewSessionStatus::AwaitingReverify;
    }

    let out = session.clone();
    save_project_sessions(data_root, &input.project_id, sessions)?;
    let tone = if out.status == ReviewSessionStatus::Escalated {
        "error"
    } else if out.counts.open_blocking > 0 {
        "warn"
    } else {
        "ok"
    };
    record_activity(
        data_root,
        "mcp",
        &input.reviewer_agent,
        "review_submit_ledger",
        &format!(
            "提交「{}」第 {} 轮审查：P0 {} · P1 {} · P2 {}",
            out.title, out.current_round, out.counts.p0, out.counts.p1, out.counts.p2
        ),
        Some(&input.project_id),
        Some(&out.session_id),
        Some(tone),
    );
    Ok(out)
}

pub fn submit_receipt(
    data_root: &Path,
    project_id: &str,
    session_id: &str,
    actor: &str,
    receipts: Vec<FixReceiptItem>,
    subject_sha: Option<&str>,
    dirty_fingerprint: &str,
) -> Result<ReviewSession, String> {
    let mut sessions = load_project_sessions(data_root, project_id);
    let session = sessions
        .iter_mut()
        .find(|s| s.session_id == session_id)
        .ok_or_else(|| "REVIEW_SESSION_NOT_FOUND".to_owned())?;
    if session.status == ReviewSessionStatus::Cancelled {
        return Err("REVIEW_SESSION_CANCELLED".to_owned());
    }

    let by_id: HashMap<String, &FixReceiptItem> = receipts
        .iter()
        .map(|r| (r.finding_id.clone(), r))
        .collect();
    if let Some(round) = session.rounds.last_mut() {
        for f in &mut round.findings {
            if let Some(rec) = by_id.get(&f.id) {
                if rec.disposition.eq_ignore_ascii_case("disputed") {
                    f.status = FindingStatus::Disputed;
                    f.dispute_reason = Some(rec.summary.clone());
                } else if rec.disposition.eq_ignore_ascii_case("wontfix") {
                    f.status = FindingStatus::Wontfix;
                    f.dispute_reason = Some(rec.summary.clone());
                } else {
                    f.status = FindingStatus::FixedPendingVerify;
                    f.root_cause_fix = Some(rec.summary.clone());
                    f.sibling_sweep = rec.sibling_sweep.clone();
                    f.guard_added = rec.guard_added.clone();
                }
            }
        }
        round.receipts.extend(receipts);
    }

    session.subject_sha = subject_sha.map(str::to_owned);
    session.dirty_fingerprint = dirty_fingerprint.to_owned();
    session.stale = false;
    session.status = ReviewSessionStatus::AwaitingReverify;
    session.counts = compute_counts(&session.rounds);
    session.updated_at = now_iso();

    let out = session.clone();
    save_project_sessions(data_root, project_id, sessions)?;
    record_activity(
        data_root,
        "mcp",
        actor,
        "review_submit_receipt",
        &format!("提交「{}」修复回执，等待独立复验", out.title),
        Some(project_id),
        Some(&out.session_id),
        Some("neutral"),
    );
    Ok(out)
}

pub fn signoff_session(
    data_root: &Path,
    project_id: &str,
    session_id: &str,
    signed_by: &str,
    summary: &str,
    current_head_sha: Option<&str>,
    current_dirty_fp: &str,
) -> Result<ReviewSession, String> {
    let mut sessions = load_project_sessions(data_root, project_id);
    let session = sessions
        .iter_mut()
        .find(|s| s.session_id == session_id)
        .ok_or_else(|| "REVIEW_SESSION_NOT_FOUND".to_owned())?;
    if session.status == ReviewSessionStatus::Cancelled {
        return Err("REVIEW_SESSION_CANCELLED".to_owned());
    }

    let latest_round = session
        .rounds
        .last()
        .ok_or_else(|| "REVIEW_ROUND_MISSING".to_owned())?;
    let counts = compute_counts(&session.rounds);
    let stale_code = latest_round.dirty_fingerprint != current_dirty_fp
        || latest_round.subject_sha.as_deref() != current_head_sha;

    let verdict = if counts.open_blocking > 0
        || counts.reopened > 0
        || counts.regression > 0
        || stale_code
    {
        SignoffVerdict::NoGo
    } else if !latest_round.unverified_scope.is_empty() {
        SignoffVerdict::ConditionalGo
    } else {
        SignoffVerdict::Go
    };

    let final_summary = if stale_code {
        format!(
            "自动拒签 (NO-GO)：工作树代码在末次审查后又发生了新改动，必须先复验。{summary}"
        )
    } else if counts.open_blocking > 0 {
        format!(
            "自动拒签 (NO-GO)：仍存在 {} 项未闭环阻塞缺陷（P0 {} · P1 {}）。{summary}",
            counts.open_blocking, counts.p0, counts.p1
        )
    } else {
        summary.to_owned()
    };

    session.counts = counts;
    session.stale = stale_code;
    session.signoff = Some(ReviewSignoffRecord {
        verdict,
        signed_at: now_iso(),
        signed_by: Some(signed_by.to_owned()),
        summary: final_summary,
        unverified_scope: latest_round.unverified_scope.clone(),
        subject_sha: current_head_sha.map(str::to_owned),
        dirty_fingerprint: current_dirty_fp.to_owned(),
    });
    session.status = if verdict == SignoffVerdict::NoGo {
        ReviewSessionStatus::AwaitingFix
    } else {
        ReviewSessionStatus::SignedOff
    };
    session.updated_at = now_iso();

    let out = session.clone();
    save_project_sessions(data_root, project_id, sessions)?;
    let verdict_label = match verdict {
        SignoffVerdict::Go => "GO 签核通过",
        SignoffVerdict::ConditionalGo => "CONDITIONAL GO 有条件通过",
        SignoffVerdict::NoGo => "NO-GO 未通过",
    };
    record_activity(
        data_root,
        "mcp",
        signed_by,
        "review_signoff",
        &format!("「{}」终审结论：{verdict_label}", out.title),
        Some(project_id),
        Some(&out.session_id),
        Some(if verdict == SignoffVerdict::NoGo { "error" } else { "ok" }),
    );
    Ok(out)
}

pub fn refresh_sessions_staleness(
    sessions: &mut [ReviewSession],
    worktree_fingerprints: &HashMap<(String, String), (Option<String>, String)>,
) {
    for s in sessions {
        if let Some((head, fp)) = worktree_fingerprints.get(&(s.project_id.clone(), s.worktree_id.clone())) {
            let changed = s.dirty_fingerprint != *fp || s.subject_sha != *head;
            if changed && matches!(s.status, ReviewSessionStatus::SignedOff | ReviewSessionStatus::AwaitingReverify) {
                s.stale = true;
            }
        }
    }
}

pub fn cancel_session(
    data_root: &Path,
    project_id: &str,
    session_id: &str,
    actor: &str,
    reason: Option<&str>,
) -> Result<ReviewSession, String> {
    let mut sessions = load_project_sessions(data_root, project_id);
    let session = sessions
        .iter_mut()
        .find(|s| s.session_id == session_id)
        .ok_or_else(|| "REVIEW_SESSION_NOT_FOUND".to_owned())?;
    session.status = ReviewSessionStatus::Cancelled;
    if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
        session.escalation_reason = Some(r.to_owned());
    }
    session.updated_at = now_iso();
    let out = session.clone();
    save_project_sessions(data_root, project_id, sessions)?;
    record_activity(
        data_root,
        if actor == "desktop" || actor == "user" { "desktop" } else { "mcp" },
        actor,
        "review_cancel",
        &format!("已取消「{}」", out.title),
        Some(project_id),
        Some(&out.session_id),
        Some("neutral"),
    );
    Ok(out)
}

pub fn delete_session(data_root: &Path, project_id: &str, session_id: &str) -> Result<bool, String> {
    let mut sessions = load_project_sessions(data_root, project_id);
    let before = sessions.len();
    sessions.retain(|s| s.session_id != session_id);
    if sessions.len() != before {
        save_project_sessions(data_root, project_id, sessions)?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample_finding(id: &str, sev: ReviewSeverity, status: FindingStatus) -> ReviewFinding {
        ReviewFinding {
            id: id.to_owned(),
            severity: sev,
            dimension: "ui-surface".to_owned(),
            file: Some("ui/src/kit/charts/common.tsx".to_owned()),
            line: Some(252),
            viewport: Some("1440x900".to_owned()),
            theme: Some("light".to_owned()),
            title: "Tooltip wraps at right edge".to_owned(),
            observed: "2 lines clipped".to_owned(),
            expected: "single line nowrap".to_owned(),
            acceptance: Some("0 clipped lines".to_owned()),
            screenshot_path: None,
            status,
            is_regression: false,
            dispute_reason: None,
            root_cause_fix: None,
            sibling_sweep: None,
            guard_added: None,
        }
    }

    #[test]
    fn p3_never_blocks_signoff_and_same_defect_trips_fuse_on_second_round() {
        let dir = tempdir().unwrap();
        let opened = open_or_advance_round(
            dir.path(),
            OpenReviewInput {
                project_id: "proj-1",
                project_name: "Helm",
                worktree_id: "main",
                worktree_path: "E:/helm",
                branch: Some("main"),
                profile: ReviewProfile::Frontend,
                playbook_id: None,
                title: None,
                goal: Some("Verify hover chart"),
                session_id: None,
                subject_sha: Some("abc1234"),
                dirty_fingerprint: "fp-1",
                actor: "desktop",
            },
        )
        .unwrap();

        // Round 1: 1 P1 + 1 P3
        let r1 = submit_ledger(
            dir.path(),
            SubmitLedgerInput {
                project_id: "proj-1".to_owned(),
                session_id: opened.session_id.clone(),
                reviewer_agent: "claude".to_owned(),
                findings: vec![
                    sample_finding("F1-01", ReviewSeverity::P1, FindingStatus::Open),
                    sample_finding("F1-02", ReviewSeverity::P3, FindingStatus::Open),
                ],
                verified_scope: vec!["1440x900 light".to_owned()],
                unverified_scope: Vec::new(),
                dom_audits: Vec::new(),
                screenshots: Vec::new(),
                summary: Some("Found 1 P1".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(r1.status, ReviewSessionStatus::AwaitingFix);
        assert_eq!(r1.counts.open_blocking, 1);

        // Attempting signoff with open P1 MUST emit NO-GO.
        let nogo = signoff_session(dir.path(), "proj-1", &opened.session_id, "claude", "try", Some("abc1234"), "fp-1").unwrap();
        assert_eq!(nogo.signoff.as_ref().unwrap().verdict, SignoffVerdict::NoGo);

        // Round 2: same F1-01 still open -> triggers Same-Defect Fuse!
        let _adv = open_or_advance_round(
            dir.path(),
            OpenReviewInput {
                project_id: "proj-1",
                project_name: "Helm",
                worktree_id: "main",
                worktree_path: "E:/helm",
                branch: Some("main"),
                profile: ReviewProfile::Frontend,
                playbook_id: None,
                title: None,
                goal: None,
                session_id: Some(&opened.session_id),
                subject_sha: Some("abc1234"),
                dirty_fingerprint: "fp-2",
                actor: "claude",
            },
        )
        .unwrap();
        let fused = submit_ledger(
            dir.path(),
            SubmitLedgerInput {
                project_id: "proj-1".to_owned(),
                session_id: opened.session_id.clone(),
                reviewer_agent: "claude".to_owned(),
                findings: vec![sample_finding("F1-01", ReviewSeverity::P1, FindingStatus::Open)],
                verified_scope: vec!["1440x900 light".to_owned()],
                unverified_scope: Vec::new(),
                dom_audits: Vec::new(),
                screenshots: Vec::new(),
                summary: None,
            },
        )
        .unwrap();
        assert_eq!(fused.status, ReviewSessionStatus::Escalated);
        assert!(fused.escalation_reason.as_deref().unwrap_or("").contains("Same-Defect Fuse"));

        // Separate session with only P3 MUST pass with GO.
        let s2 = open_or_advance_round(
            dir.path(),
            OpenReviewInput {
                project_id: "proj-1",
                project_name: "Helm",
                worktree_id: "main",
                worktree_path: "E:/helm",
                branch: Some("main"),
                profile: ReviewProfile::Fast,
                playbook_id: None,
                title: None,
                goal: None,
                session_id: None,
                subject_sha: Some("def5678"),
                dirty_fingerprint: "fp-clean",
                actor: "codex",
            },
        )
        .unwrap();
        let _ = submit_ledger(
            dir.path(),
            SubmitLedgerInput {
                project_id: "proj-1".to_owned(),
                session_id: s2.session_id.clone(),
                reviewer_agent: "codex".to_owned(),
                findings: vec![sample_finding("F2-01", ReviewSeverity::P3, FindingStatus::Open)],
                verified_scope: vec!["unit tests".to_owned()],
                unverified_scope: Vec::new(),
                dom_audits: Vec::new(),
                screenshots: Vec::new(),
                summary: None,
            },
        )
        .unwrap();
        let go = signoff_session(dir.path(), "proj-1", &s2.session_id, "codex", "clean", Some("def5678"), "fp-clean").unwrap();
        assert_eq!(go.signoff.as_ref().unwrap().verdict, SignoffVerdict::Go);
    }
}
