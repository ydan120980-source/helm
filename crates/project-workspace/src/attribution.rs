//! Pure commit & PR ↔ Agent session cost attribution engine.
//!
//! Matching priority:
//! 1. `exact`: commit body carries `Helm-Session:` / `Session-Key:` / session ID, or a
//!    single session in the same worktree covers the exact commit timestamp.
//! 2. `window`: sessions whose normalized `cwd` matches the worktree path (or a child dir)
//!    and overlap `[commit_ts - 45m, commit_ts + 2m]`.
//! 3. `unattributed`: human commits or unmatched commits stay honestly unattributed ($0).
//!
//! Anti-double-counting guarantee: when one session matches `K > 1` commits in the same
//! batch, its tokens and estimated USD cost are split evenly (`1 / K`) across those commits
//! so summing commit attributions never exceeds the underlying session's actual total.

use super::paths::{normalize_raw_path, now_iso};
use super::state_db::CommitAttributionRecord;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

const WINDOW_BEFORE_MS: i64 = 45 * 60 * 1000;
const WINDOW_AFTER_MS: i64 = 2 * 60 * 1000;

#[derive(Debug, Clone)]
pub struct SessionAttributionInput {
    pub session_key: String,
    pub agent: String,
    pub model: String,
    pub cwd: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub tokens: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone)]
pub struct CommitAttributionInput {
    pub sha: String,
    pub branch: String,
    pub worktree_id: String,
    pub worktree_path: String,
    pub timestamp_ms: i64,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCostSummary {
    pub worktree_id: String,
    pub branch: String,
    pub commit_count: usize,
    pub attributed_commit_count: usize,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
    pub primary_agent: Option<String>,
    pub active_agents: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrCostSummary {
    pub pr_number: u64,
    pub head_ref: String,
    pub commit_count: usize,
    pub attributed_commit_count: usize,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
    pub primary_agent: Option<String>,
}

fn cwd_matches_worktree(session_cwd_norm: &str, worktree_norm: &str) -> bool {
    if session_cwd_norm.is_empty() || worktree_norm.is_empty() {
        return false;
    }
    session_cwd_norm == worktree_norm
        || session_cwd_norm
            .strip_prefix(worktree_norm)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn extract_explicit_session_ref(body: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim();
        for prefix in ["Helm-Session:", "Session-Key:", "Session-Id:"] {
            if let Some(rest) = trimmed
                .get(..prefix.len())
                .filter(|h| h.eq_ignore_ascii_case(prefix))
                .map(|_| trimmed[prefix.len()..].trim())
            {
                if !rest.is_empty() {
                    return Some(rest.to_owned());
                }
            }
        }
    }
    None
}

/// Attributes commits to sessions with strict anti-double-counting share splitting.
pub fn attribute_commits(
    project_id: &str,
    commits: &[CommitAttributionInput],
    sessions: &[SessionAttributionInput],
) -> Vec<CommitAttributionRecord> {
    let computed_at = now_iso();
    let norm_sessions: Vec<(String, &SessionAttributionInput)> = sessions
        .iter()
        .map(|s| (normalize_raw_path(&s.cwd), s))
        .collect();

    // First pass: determine candidate matched session indices and confidence per commit.
    let mut matches_per_commit: Vec<(&'static str, Vec<usize>)> = Vec::with_capacity(commits.len());
    let mut session_hit_counts: HashMap<usize, usize> = HashMap::new();

    for commit in commits {
        let wt_norm = normalize_raw_path(&commit.worktree_path);
        let explicit_ref = extract_explicit_session_ref(&commit.body);

        if let Some(ref wanted) = explicit_ref {
            if let Some((idx, _)) = norm_sessions
                .iter()
                .enumerate()
                .find(|(_, (_, s))| s.session_key == *wanted || s.session_key.ends_with(wanted))
            {
                *session_hit_counts.entry(idx).or_insert(0) += 1;
                matches_per_commit.push(("exact", vec![idx]));
                continue;
            }
        }

        let mut exact_indices = Vec::new();
        let mut window_indices = Vec::new();
        for (idx, (cwd_norm, sess)) in norm_sessions.iter().enumerate() {
            if !cwd_matches_worktree(cwd_norm, &wt_norm) {
                continue;
            }
            let s_start = sess.start_ms.min(sess.end_ms);
            let s_end = sess.start_ms.max(sess.end_ms);
            if commit.timestamp_ms >= s_start
                && commit.timestamp_ms <= s_end.saturating_add(WINDOW_AFTER_MS)
            {
                exact_indices.push(idx);
            } else {
                let win_lo = commit.timestamp_ms.saturating_sub(WINDOW_BEFORE_MS);
                let win_hi = commit.timestamp_ms.saturating_add(WINDOW_AFTER_MS);
                if s_end >= win_lo && s_start <= win_hi {
                    window_indices.push(idx);
                }
            }
        }

        if exact_indices.len() == 1 {
            let idx = exact_indices[0];
            *session_hit_counts.entry(idx).or_insert(0) += 1;
            matches_per_commit.push(("exact", vec![idx]));
        } else if !exact_indices.is_empty() {
            for &idx in &exact_indices {
                *session_hit_counts.entry(idx).or_insert(0) += 1;
            }
            matches_per_commit.push(("window", exact_indices));
        } else if !window_indices.is_empty() {
            for &idx in &window_indices {
                *session_hit_counts.entry(idx).or_insert(0) += 1;
            }
            matches_per_commit.push(("window", window_indices));
        } else {
            matches_per_commit.push(("unattributed", Vec::new()));
        }
    }

    // Second pass: allocate each matched session's tokens/cost split evenly across its hits.
    let mut out = Vec::with_capacity(commits.len());
    for (commit, (confidence, matched)) in commits.iter().zip(matches_per_commit.into_iter()) {
        if matched.is_empty() {
            out.push(CommitAttributionRecord {
                project_id: project_id.to_owned(),
                sha: commit.sha.clone(),
                branch: commit.branch.clone(),
                worktree_id: commit.worktree_id.clone(),
                session_key: String::new(),
                agent: String::new(),
                model: String::new(),
                tokens: 0,
                cost_usd: 0.0,
                confidence: "unattributed".to_owned(),
                computed_at: computed_at.clone(),
            });
            continue;
        }

        let mut total_tokens = 0.0_f64;
        let mut total_cost = 0.0_f64;
        let mut primary_idx = matched[0];
        let mut best_share_tokens = -1.0_f64;

        for &idx in &matched {
            let sess = norm_sessions[idx].1;
            let hits = (*session_hit_counts.get(&idx).unwrap_or(&1)).max(1) as f64;
            let share_tokens = (sess.tokens as f64) / hits;
            let share_cost = if sess.cost_usd.is_finite() && sess.cost_usd > 0.0 {
                sess.cost_usd / hits
            } else {
                0.0
            };
            total_tokens += share_tokens;
            total_cost += share_cost;
            if share_tokens > best_share_tokens {
                best_share_tokens = share_tokens;
                primary_idx = idx;
            }
        }

        let primary = norm_sessions[primary_idx].1;
        out.push(CommitAttributionRecord {
            project_id: project_id.to_owned(),
            sha: commit.sha.clone(),
            branch: commit.branch.clone(),
            worktree_id: commit.worktree_id.clone(),
            session_key: primary.session_key.clone(),
            agent: primary.agent.clone(),
            model: primary.model.clone(),
            tokens: total_tokens.round().max(0.0) as u64,
            cost_usd: (total_cost * 10_000.0).round() / 10_000.0,
            confidence: confidence.to_owned(),
            computed_at: computed_at.clone(),
        });
    }

    out
}

/// Aggregates commit attribution rows by worktree, also merging active session agents on that worktree.
pub fn summarize_worktree_costs(
    attributions: &[CommitAttributionRecord],
    worktree_agents: &HashMap<String, Vec<String>>,
) -> HashMap<String, WorktreeCostSummary> {
    let mut by_wt: HashMap<String, Vec<&CommitAttributionRecord>> = HashMap::new();
    for row in attributions {
        if !row.worktree_id.is_empty() {
            by_wt.entry(row.worktree_id.clone()).or_default().push(row);
        }
    }

    let mut result = HashMap::new();
    for (wt_id, rows) in by_wt {
        let mut agent_cost: BTreeMap<String, (f64, u64)> = BTreeMap::new();
        let mut total_tokens = 0u64;
        let mut total_cost = 0.0_f64;
        let mut attributed = 0usize;
        let branch = rows
            .iter()
            .find(|r| !r.branch.is_empty())
            .map(|r| r.branch.clone())
            .unwrap_or_default();

        for r in &rows {
            if r.confidence != "unattributed" {
                attributed += 1;
                total_tokens = total_tokens.saturating_add(r.tokens);
                total_cost += r.cost_usd;
                if !r.agent.is_empty() {
                    let e = agent_cost.entry(r.agent.clone()).or_insert((0.0, 0));
                    e.0 += r.cost_usd;
                    e.1 = e.1.saturating_add(r.tokens);
                }
            }
        }

        let mut active_agents: Vec<String> = worktree_agents
            .get(&wt_id)
            .cloned()
            .unwrap_or_default();
        for ag in agent_cost.keys() {
            if !active_agents.contains(ag) {
                active_agents.push(ag.clone());
            }
        }

        let primary_agent = agent_cost
            .into_iter()
            .max_by(|a, b| {
                a.1 .0
                    .total_cmp(&b.1 .0)
                    .then_with(|| a.1 .1.cmp(&b.1 .1))
            })
            .map(|(ag, _)| ag)
            .or_else(|| active_agents.first().cloned());

        result.insert(
            wt_id.clone(),
            WorktreeCostSummary {
                worktree_id: wt_id,
                branch,
                commit_count: rows.len(),
                attributed_commit_count: attributed,
                total_tokens,
                estimated_cost_usd: (total_cost * 10_000.0).round() / 10_000.0,
                primary_agent,
                active_agents,
            },
        );
    }
    result
}

/// Aggregates attributed costs for a PR by matching its `head_ref` branch commits.
pub fn summarize_pr_cost(
    pr_number: u64,
    head_ref: &str,
    attributions: &[CommitAttributionRecord],
) -> PrCostSummary {
    let mut agent_cost: BTreeMap<String, (f64, u64)> = BTreeMap::new();
    let mut commit_count = 0usize;
    let mut attributed_commit_count = 0usize;
    let mut total_tokens = 0u64;
    let mut total_cost = 0.0_f64;

    for row in attributions {
        if row.branch != head_ref {
            continue;
        }
        commit_count += 1;
        if row.confidence != "unattributed" {
            attributed_commit_count += 1;
            total_tokens = total_tokens.saturating_add(row.tokens);
            total_cost += row.cost_usd;
            if !row.agent.is_empty() {
                let e = agent_cost.entry(row.agent.clone()).or_insert((0.0, 0));
                e.0 += row.cost_usd;
                e.1 = e.1.saturating_add(row.tokens);
            }
        }
    }

    let primary_agent = agent_cost
        .into_iter()
        .max_by(|a, b| {
            a.1 .0
                .total_cmp(&b.1 .0)
                .then_with(|| a.1 .1.cmp(&b.1 .1))
        })
        .map(|(ag, _)| ag);

    PrCostSummary {
        pr_number,
        head_ref: head_ref.to_owned(),
        commit_count,
        attributed_commit_count,
        total_tokens,
        estimated_cost_usd: (total_cost * 10_000.0).round() / 10_000.0,
        primary_agent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_session_cost_across_multiple_commits_without_double_counting() {
        let base = 1_780_000_000_000i64;
        let sessions = vec![SessionAttributionInput {
            session_key: "claude:sess-1".to_owned(),
            agent: "claude".to_owned(),
            model: "claude-opus-4-6".to_owned(),
            cwd: "E:/repo/helm-wt1".to_owned(),
            start_ms: base - 20 * 60 * 1000,
            end_ms: base + 10 * 60 * 1000,
            tokens: 1_000_000,
            cost_usd: 12.0,
        }];
        let commits = vec![
            CommitAttributionInput {
                sha: "aaa1111".to_owned(),
                branch: "feat/a".to_owned(),
                worktree_id: "wt-1".to_owned(),
                worktree_path: "E:\\repo\\helm-wt1".to_owned(),
                timestamp_ms: base,
                body: String::new(),
            },
            CommitAttributionInput {
                sha: "bbb2222".to_owned(),
                branch: "feat/a".to_owned(),
                worktree_id: "wt-1".to_owned(),
                worktree_path: "E:/repo/helm-wt1".to_owned(),
                timestamp_ms: base + 5 * 60 * 1000,
                body: String::new(),
            },
            CommitAttributionInput {
                sha: "ccc3333".to_owned(),
                branch: "feat/other".to_owned(),
                worktree_id: "wt-2".to_owned(),
                worktree_path: "E:/repo/helm-wt2".to_owned(),
                timestamp_ms: base + 60 * 60 * 1000,
                body: "manual human commit".to_owned(),
            },
        ];

        let rows = attribute_commits("proj-1", &commits, &sessions);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].confidence, "exact");
        assert_eq!(rows[1].confidence, "exact");
        assert_eq!(rows[0].tokens + rows[1].tokens, 1_000_000);
        assert!((rows[0].cost_usd + rows[1].cost_usd - 12.0).abs() < 0.001);
        assert_eq!(rows[2].confidence, "unattributed");
        assert_eq!(rows[2].cost_usd, 0.0);

        let pr_sum = summarize_pr_cost(481, "feat/a", &rows);
        assert_eq!(pr_sum.commit_count, 2);
        assert_eq!(pr_sum.attributed_commit_count, 2);
        assert!((pr_sum.estimated_cost_usd - 12.0).abs() < 0.001);
        assert_eq!(pr_sum.primary_agent.as_deref(), Some("claude"));
    }

    #[test]
    fn explicit_trailer_beats_time_window() {
        let base = 1_780_000_000_000i64;
        let sessions = vec![SessionAttributionInput {
            session_key: "codex:explicit-99".to_owned(),
            agent: "codex".to_owned(),
            model: "gpt-5.4-codex".to_owned(),
            cwd: "E:/other".to_owned(),
            start_ms: base - 999_999_999,
            end_ms: base - 999_000_000,
            tokens: 500_000,
            cost_usd: 4.5,
        }];
        let commits = vec![CommitAttributionInput {
            sha: "ddd4444".to_owned(),
            branch: "feat/b".to_owned(),
            worktree_id: "wt-1".to_owned(),
            worktree_path: "E:/repo/helm".to_owned(),
            timestamp_ms: base,
            body: "Add feature\n\nHelm-Session: codex:explicit-99".to_owned(),
        }];
        let rows = attribute_commits("proj-1", &commits, &sessions);
        assert_eq!(rows[0].confidence, "exact");
        assert_eq!(rows[0].agent, "codex");
        assert_eq!(rows[0].tokens, 500_000);
    }
}
