//! Cross-engine declarative data-source resolver for `CustomViewSpec`.
//!
//! Keeps the crate dependency DAG strictly acyclic:
//! `helm-agent-mesh` stays independent of `usage-engine`; `src-tauri/src/view_resolver.rs`
//! orchestrates read-only queries across `project-workspace`, `helm-governance`,
//! `helm-agent-mesh`, and `usage-engine` to materialize live `SurfaceBlock[]` snapshots.

use helm_agent_mesh::{
    build_handoff_bundle, build_perf_evidence_cards, load_all_sessions, load_all_workspace_items,
    load_perf_autopsies, load_workspace_items, match_lessons_for_project, now_iso,
    write_handoff_to_project, CustomViewSpec, HandoffBuildInput, HandoffBundle, HandoffSections,
    HandoffSessionExcerpt, KvRow, ListItemDatum, MetricDatum, PerfEvidenceVerdict,
    ProgressItemDatum, ReviewSessionStatus, SurfaceBlock, ViewDataBinding, ViewDataSourceKind,
    WorkspaceItemKind, WorkspaceItemStatus,
};
use helm_governance::{
    collect_worktree_changes, load_contract, load_ledger, load_policy_effective,
};
use project_workspace::{
    display_path, fast_git_summary, group_project_candidates, project_id_for_key, read_saved_roots,
    worktree_id_for_path,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use usage_engine::context_health::{
    extract_session_handoff_excerpt, inspect_context_health, ContextHealthFilter,
    ContextHealthLevel,
};
use usage_engine::ledger_db::LedgerDb;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedCustomView {
    pub view: CustomViewSpec,
    pub resolved_at: String,
    pub resolved_blocks: Vec<SurfaceBlock>,
    pub binding_data: BTreeMap<String, Value>,
}

fn format_compact_tokens(tokens: f64) -> String {
    if !tokens.is_finite() || tokens <= 0.0 {
        return "0".to_owned();
    }
    if tokens >= 1_000_000_000.0 {
        format!("{:.2}B", tokens / 1_000_000_000.0)
    } else if tokens >= 1_000_000.0 {
        format!("{:.1}M", tokens / 1_000_000.0)
    } else if tokens >= 1_000.0 {
        format!("{:.1}K", tokens / 1_000.0)
    } else {
        format!("{:.0}", tokens)
    }
}

fn resolve_projects_summary(
    usage_dir: &Path,
    binding: &ViewDataBinding,
) -> (Vec<SurfaceBlock>, Value) {
    let manual = read_saved_roots(&usage_dir.join("workspace-projects.json"));
    let inventory = read_saved_roots(&usage_dir.join("agent-projects.json"));
    let sessions = LedgerDb::query_project_session_cwds_readonly(usage_dir);
    let groups = group_project_candidates(manual, inventory, sessions);
    let all_reviews = load_all_sessions(usage_dir);
    let active_reviews = all_reviews
        .iter()
        .filter(|s| {
            !matches!(
                s.status,
                ReviewSessionStatus::SignedOff | ReviewSessionStatus::Cancelled
            )
        })
        .count();
    let ws_items = load_all_workspace_items(usage_dir);
    let pending_decisions = ws_items
        .iter()
        .filter(|i| i.kind == WorkspaceItemKind::Decision && i.status == WorkspaceItemStatus::PendingHuman)
        .count();

    let limit = binding.limit.unwrap_or(6).clamp(1, 20);
    let mut rows = Vec::new();
    let mut json_projects = Vec::new();
    for g in groups.iter().take(limit) {
        let id = project_id_for_key(&g.key);
        let mut root = g.dirs[0].dir.clone();
        let mut branch = None;
        if let Some(cd) = g.common_dir.as_deref() {
            if let Some(fast) = fast_git_summary(cd, &root, &id) {
                if fast.root.is_dir() {
                    root = fast.root;
                }
                branch = fast.branch;
            }
        }
        let name = root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&id)
            .to_owned();
        rows.push(ListItemDatum {
            title: name.clone(),
            subtitle: Some(display_path(&root)),
            meta: branch.clone(),
            badge: None,
            tone: Some("neutral".to_owned()),
            file: None,
            line: None,
        });
        json_projects.push(json!({
            "projectId": id,
            "name": name,
            "root": display_path(&root),
            "branch": branch
        }));
    }

    let title = binding.title.clone().or_else(|| Some("项目总览".to_owned()));
    let mut blocks = vec![SurfaceBlock::Metrics {
        title: title.clone(),
        items: vec![
            MetricDatum {
                label: "已发现项目".to_owned(),
                value: groups.len().to_string(),
                delta: None,
                tone: Some("neutral".to_owned()),
            },
            MetricDatum {
                label: "进行中审查".to_owned(),
                value: active_reviews.to_string(),
                delta: None,
                tone: Some(if active_reviews > 0 { "accent" } else { "neutral" }.to_owned()),
            },
            MetricDatum {
                label: "待拍板决定".to_owned(),
                value: pending_decisions.to_string(),
                delta: None,
                tone: Some(if pending_decisions > 0 { "warn" } else { "ok" }.to_owned()),
            },
        ],
    }];
    if !rows.is_empty() {
        blocks.push(SurfaceBlock::List {
            title: None,
            items: rows,
        });
    }
    (
        blocks,
        json!({
            "projectCount": groups.len(),
            "activeReviews": active_reviews,
            "pendingDecisions": pending_decisions,
            "projects": json_projects
        }),
    )
}

fn resolve_git_worktrees(
    project_root: Option<&Path>,
    binding: &ViewDataBinding,
) -> (Vec<SurfaceBlock>, Value) {
    let title = binding
        .title
        .clone()
        .or_else(|| Some("工作树实时状态".to_owned()));
    let Some(root) = project_root.filter(|p| p.is_dir()) else {
        return (
            vec![SurfaceBlock::Callout {
                title,
                body: "请先选择一个有效的本地项目目录以查看工作树变更。".to_owned(),
                tone: Some("neutral".to_owned()),
            }],
            json!({ "available": false }),
        );
    };
    let snap = collect_worktree_changes(root, None);
    let limit = binding.limit.unwrap_or(8).clamp(1, 20);
    let mut blocks = vec![SurfaceBlock::Kv {
        title,
        rows: vec![
            KvRow {
                key: "当前分支".to_owned(),
                value: snap.branch.clone().unwrap_or_else(|| "detached".to_owned()),
                mono: true,
                file: None,
                line: None,
            },
            KvRow {
                key: "HEAD".to_owned(),
                value: snap
                    .head_sha
                    .as_deref()
                    .map(|s| s.chars().take(8).collect())
                    .unwrap_or_else(|| "—".to_owned()),
                mono: true,
                file: None,
                line: None,
            },
            KvRow {
                key: "工作区改动".to_owned(),
                value: format!("{} 个文件", snap.changed_files.len()),
                mono: false,
                file: None,
                line: None,
            },
        ],
    }];
    if !snap.changed_files.is_empty() {
        blocks.push(SurfaceBlock::List {
            title: Some("改动文件".to_owned()),
            items: snap
                .changed_files
                .iter()
                .take(limit)
                .map(|(path, status)| ListItemDatum {
                    title: path.clone(),
                    subtitle: None,
                    meta: None,
                    badge: Some(status.clone()),
                    tone: Some("neutral".to_owned()),
                    file: Some(path.clone()),
                    line: None,
                })
                .collect(),
        });
    }
    (
        blocks,
        json!({
            "available": true,
            "isGit": snap.is_git,
            "branch": snap.branch,
            "headSha": snap.head_sha,
            "dirtyCount": snap.changed_files.len(),
            "files": snap.changed_files.iter().take(limit).map(|(p, s)| json!({"path": p, "status": s})).collect::<Vec<_>>()
        }),
    )
}

fn resolve_governance_status(
    usage_dir: &Path,
    project_id: Option<&str>,
    project_root: Option<&Path>,
    binding: &ViewDataBinding,
) -> (Vec<SurfaceBlock>, Value) {
    let title = binding
        .title
        .clone()
        .or_else(|| Some("代码检查与任务契约".to_owned()));
    let Some(pid) = binding.scope_project_id.as_deref().or(project_id) else {
        return (
            vec![SurfaceBlock::Callout {
                title,
                body: "未指定项目范围，切换到具体项目后显示任务契约与检查记录。".to_owned(),
                tone: Some("neutral".to_owned()),
            }],
            json!({ "available": false }),
        );
    };
    let wt_id = project_root
        .filter(|p| p.is_dir())
        .map(|p| worktree_id_for_path(pid, p))
        .unwrap_or_else(|| "main".to_owned());
    let contract = load_contract(usage_dir, pid, &wt_id);
    let ledger = load_ledger(usage_dir, pid);
    let policy_count = project_root
        .filter(|p| p.is_dir())
        .map(|p| load_policy_effective(usage_dir, pid, p).protected_paths.len())
        .unwrap_or(0);

    let latest = ledger.first();
    let mut rows = vec![
        KvRow {
            key: "任务契约".to_owned(),
            value: contract
                .as_ref()
                .map(|c| c.goal.clone())
                .unwrap_or_else(|| "未设定".to_owned()),
            mono: false,
            file: None,
            line: None,
        },
        KvRow {
            key: "受保护路径规则".to_owned(),
            value: format!("{policy_count} 条"),
            mono: false,
            file: None,
            line: None,
        },
        KvRow {
            key: "最近检查".to_owned(),
            value: latest
                .map(|r| format!("{:?} · {}", r.overall_status, r.finished_at))
                .unwrap_or_else(|| "暂无记录".to_owned()),
            mono: false,
            file: None,
            line: None,
        },
    ];
    if let Some(c) = &contract {
        let done = c.acceptance.iter().filter(|a| a.checked).count();
        rows.push(KvRow {
            key: "验收项进度".to_owned(),
            value: format!("{done} / {}", c.acceptance.len()),
            mono: false,
            file: None,
            line: None,
        });
    }
    (
        vec![SurfaceBlock::Kv { title, rows }],
        json!({
            "available": true,
            "hasContract": contract.is_some(),
            "protectedRuleCount": policy_count,
            "recentRunCount": ledger.len()
        }),
    )
}

fn resolve_workspace_items(
    usage_dir: &Path,
    project_id: Option<&str>,
    binding: &ViewDataBinding,
) -> (Vec<SurfaceBlock>, Value) {
    let pid = binding.scope_project_id.as_deref().or(project_id);
    let mut items = match pid {
        Some(id) => load_workspace_items(usage_dir, id),
        None => load_all_workspace_items(usage_dir),
    };
    items.retain(|i| !i.status.is_closed());
    let limit = binding.limit.unwrap_or(8).clamp(1, 20);
    let title = binding
        .title
        .clone()
        .or_else(|| Some("活跃协同事项".to_owned()));

    if items.is_empty() {
        return (
            vec![SurfaceBlock::Callout {
                title,
                body: "当前没有待处理计划、发现或待拍板事项。".to_owned(),
                tone: Some("ok".to_owned()),
            }],
            json!({ "count": 0, "items": [] }),
        );
    }

    let list_rows: Vec<ListItemDatum> = items
        .iter()
        .take(limit)
        .map(|it| ListItemDatum {
            title: it.title.clone(),
            subtitle: it.summary.clone(),
            meta: Some(it.source_agent.clone()),
            badge: Some(it.kind.label().to_owned()),
            tone: Some(
                if it.status == WorkspaceItemStatus::PendingHuman {
                    "warn"
                } else {
                    "neutral"
                }
                .to_owned(),
            ),
            file: it.finding.as_ref().and_then(|f| f.file.clone()),
            line: it.finding.as_ref().and_then(|f| f.line),
        })
        .collect();
    let count = items.len();
    (
        vec![SurfaceBlock::List {
            title,
            items: list_rows,
        }],
        json!({ "count": count }),
    )
}

fn resolve_recent_sessions(
    usage_dir: &Path,
    binding: &ViewDataBinding,
) -> (Vec<SurfaceBlock>, Value) {
    let limit = binding.limit.unwrap_or(6).clamp(1, 20);
    let (sessions, _, _, _, _) = LedgerDb::query_recent_usage_summary_readonly(usage_dir, limit);
    let title = binding
        .title
        .clone()
        .or_else(|| Some("最近会话".to_owned()));
    if sessions.is_empty() {
        return (
            vec![SurfaceBlock::Callout {
                title,
                body: "暂无可展示的近期会话记录。".to_owned(),
                tone: Some("neutral".to_owned()),
            }],
            json!({ "count": 0, "sessions": [] }),
        );
    }
    let items: Vec<ListItemDatum> = sessions
        .iter()
        .map(|(key, agent, stitle, cwd, _ts, tokens, turns)| {
            let label = if stitle.trim().is_empty() {
                key.clone()
            } else {
                stitle.clone()
            };
            ListItemDatum {
                title: label,
                subtitle: (!cwd.is_empty()).then(|| cwd.clone()),
                meta: Some(format!("{} tok · {} 轮", format_compact_tokens(*tokens), turns)),
                badge: Some(agent.clone()),
                tone: Some("neutral".to_owned()),
                file: None,
                line: None,
            }
        })
        .collect();
    (
        vec![SurfaceBlock::List { title, items }],
        json!({ "count": sessions.len() }),
    )
}

fn resolve_usage_window(
    usage_dir: &Path,
    binding: &ViewDataBinding,
) -> (Vec<SurfaceBlock>, Value) {
    let (_, tok_24h, rec_24h, tok_7d, rec_7d) =
        LedgerDb::query_recent_usage_summary_readonly(usage_dir, 1);
    let title = binding
        .title
        .clone()
        .or_else(|| Some("近期用量窗口".to_owned()));
    (
        vec![SurfaceBlock::Metrics {
            title,
            items: vec![
                MetricDatum {
                    label: "近 24 小时 Token".to_owned(),
                    value: format_compact_tokens(tok_24h),
                    delta: Some(format!("{rec_24h} 次调用")),
                    tone: Some("neutral".to_owned()),
                },
                MetricDatum {
                    label: "近 7 天 Token".to_owned(),
                    value: format_compact_tokens(tok_7d),
                    delta: Some(format!("{rec_7d} 次调用")),
                    tone: Some("neutral".to_owned()),
                },
            ],
        }],
        json!({
            "tokens24h": tok_24h,
            "records24h": rec_24h,
            "tokens7d": tok_7d,
            "records7d": rec_7d
        }),
    )
}

fn resolve_quota_summary(binding: &ViewDataBinding) -> (Vec<SurfaceBlock>, Value) {
    let title = binding
        .title
        .clone()
        .or_else(|| Some("额度摘要".to_owned()));
    (
        vec![SurfaceBlock::Callout {
            title,
            body: "额度详情由概览页实时采集展示；点击下方可跳转查看完整窗口额度。".to_owned(),
            tone: Some("neutral".to_owned()),
        }],
        json!({ "available": true }),
    )
}

fn resolve_context_health(
    usage_dir: &Path,
    project_root: Option<&Path>,
    binding: &ViewDataBinding,
) -> (Vec<SurfaceBlock>, Value) {
    let limit = binding.limit.unwrap_or(6).clamp(1, 20);
    let summary = inspect_context_health(
        usage_dir,
        &ContextHealthFilter {
            cwd_prefix: project_root.filter(|p| p.is_dir()).map(display_path),
            hours: Some(24),
            limit: Some(limit),
            ..Default::default()
        },
    );
    let title = binding
        .title
        .clone()
        .or_else(|| Some("上下文健康概览（近 24 小时）".to_owned()));
    let mut blocks = vec![SurfaceBlock::Metrics {
        title,
        items: vec![
            MetricDatum {
                label: "活跃会话".to_owned(),
                value: summary.total_sessions.to_string(),
                delta: None,
                tone: Some("neutral".to_owned()),
            },
            MetricDatum {
                label: "临界/击穿".to_owned(),
                value: summary.critical_count.to_string(),
                delta: None,
                tone: Some(if summary.critical_count > 0 { "error" } else { "ok" }.to_owned()),
            },
            MetricDatum {
                label: "建议压缩/交接".to_owned(),
                value: summary.compact_soon_count.to_string(),
                delta: None,
                tone: Some(if summary.compact_soon_count > 0 { "warn" } else { "neutral" }.to_owned()),
            },
        ],
    }];
    let prog: Vec<ProgressItemDatum> = summary
        .items
        .iter()
        .take(limit)
        .map(|it| {
            let tone = match it.level {
                ContextHealthLevel::Critical => "error",
                ContextHealthLevel::CompactSoon => "warn",
                ContextHealthLevel::Watch => "accent",
                ContextHealthLevel::Healthy => "ok",
                ContextHealthLevel::Unknown => "neutral",
            };
            let val_label = match (it.occupancy_pct, it.latest_context_tokens) {
                (Some(pct), Some(tok)) => format!("{pct:.0}% · {}", format_compact_tokens(tok as f64)),
                (None, Some(tok)) => format!("{} · 上限未知", format_compact_tokens(tok as f64)),
                _ => "未知".to_owned(),
            };
            ProgressItemDatum {
                label: format!("{} · {}", it.agent, it.title),
                value_label: Some(val_label),
                percent: it.occupancy_pct.unwrap_or(0.0),
                tone: Some(tone.to_owned()),
                detail: it.cache_drop_detail.clone(),
            }
        })
        .collect();
    if !prog.is_empty() {
        blocks.push(SurfaceBlock::ProgressList {
            title: Some("活跃会话占用".to_owned()),
            items: prog,
        });
    }
    (blocks, serde_json::to_value(&summary).unwrap_or_else(|_| json!({})))
}

fn resolve_lessons(
    usage_dir: &Path,
    project_id: Option<&str>,
    project_root: Option<&Path>,
    binding: &ViewDataBinding,
) -> (Vec<SurfaceBlock>, Value) {
    let pid = binding.scope_project_id.as_deref().or(project_id);
    let dirty_paths: Vec<String> = project_root
        .filter(|p| p.is_dir())
        .map(|p| {
            collect_worktree_changes(p, None)
                .changed_files
                .into_iter()
                .map(|(path, _)| path)
                .collect()
        })
        .unwrap_or_default();
    let limit = binding.limit.unwrap_or(8).clamp(1, 20);
    let matched = match_lessons_for_project(usage_dir, pid, &dirty_paths, limit);
    let title = binding
        .title
        .clone()
        .or_else(|| Some("项目防踩坑红线（错题本）".to_owned()));
    if matched.is_empty() {
        return (
            vec![SurfaceBlock::Callout {
                title,
                body: "当前项目暂无已记录的防踩坑错题。".to_owned(),
                tone: Some("neutral".to_owned()),
            }],
            json!({ "count": 0, "lessons": [] }),
        );
    }
    let items: Vec<ListItemDatum> = matched
        .iter()
        .map(|l| ListItemDatum {
            title: l.rule.clone(),
            subtitle: Some(format!("踩坑现象：{}", l.symptom)),
            meta: (!l.trigger_paths.is_empty()).then(|| l.trigger_paths.join(", ")),
            badge: Some(l.category.label().to_owned()),
            tone: Some("neutral".to_owned()),
            file: None,
            line: None,
        })
        .collect();
    let data = serde_json::to_value(&matched).unwrap_or_else(|_| json!([]));
    (
        vec![SurfaceBlock::List { title, items }],
        json!({ "count": matched.len(), "lessons": data }),
    )
}

pub(crate) fn resolve_custom_view(
    usage_dir: &Path,
    view: &CustomViewSpec,
    active_project_id: Option<&str>,
    active_project_root: Option<&Path>,
) -> ResolvedCustomView {
    let effective_pid = view.project_id.as_deref().or(active_project_id);
    let mut resolved_blocks: Vec<SurfaceBlock> = Vec::new();
    let mut binding_data: BTreeMap<String, Value> = BTreeMap::new();

    for binding in &view.data_sources {
        let binding_pid = binding.scope_project_id.as_deref().or(effective_pid);
        let override_root: Option<PathBuf> = match binding.scope_project_id.as_deref() {
            Some(pid) if Some(pid) != active_project_id => {
                resolve_project_root_from_id(usage_dir, pid)
            }
            _ => None,
        };
        let binding_root: Option<&Path> = override_root.as_deref().or(active_project_root);
        let (blocks, data) = match binding.source {
            ViewDataSourceKind::ProjectsSummary => resolve_projects_summary(usage_dir, binding),
            ViewDataSourceKind::GitWorktrees => resolve_git_worktrees(binding_root, binding),
            ViewDataSourceKind::GovernanceStatus => {
                resolve_governance_status(usage_dir, binding_pid, binding_root, binding)
            }
            ViewDataSourceKind::WorkspaceItems => {
                resolve_workspace_items(usage_dir, binding_pid, binding)
            }
            ViewDataSourceKind::RecentSessions => resolve_recent_sessions(usage_dir, binding),
            ViewDataSourceKind::UsageWindow => resolve_usage_window(usage_dir, binding),
            ViewDataSourceKind::QuotaSummary => resolve_quota_summary(binding),
            ViewDataSourceKind::ContextHealth => {
                resolve_context_health(usage_dir, binding_root, binding)
            }
            ViewDataSourceKind::Lessons => {
                resolve_lessons(usage_dir, binding_pid, binding_root, binding)
            }
            ViewDataSourceKind::PerfEvidence => {
                let runs = load_perf_autopsies(usage_dir, binding_pid);
                let cards = build_perf_evidence_cards(&runs);
                let limit = binding.limit.unwrap_or(6).clamp(1, 20);
                let items: Vec<ListItemDatum> = cards
                    .iter()
                    .take(limit)
                    .map(|c| ListItemDatum {
                        title: c.title.clone(),
                        subtitle: Some(c.plain_summary.clone()),
                        meta: Some(c.headline.clone()),
                        badge: Some(match c.verdict {
                            PerfEvidenceVerdict::VerifiedFaster => "实测提速".to_owned(),
                            PerfEvidenceVerdict::Regressed => "存在回退".to_owned(),
                            PerfEvidenceVerdict::Mixed => "喜忧参半".to_owned(),
                            PerfEvidenceVerdict::InsufficientEvidence => "证据不足".to_owned(),
                        }),
                        tone: Some(match c.verdict {
                            PerfEvidenceVerdict::VerifiedFaster => "ok".to_owned(),
                            PerfEvidenceVerdict::Regressed => "error".to_owned(),
                            PerfEvidenceVerdict::Mixed => "warn".to_owned(),
                            PerfEvidenceVerdict::InsufficientEvidence => "neutral".to_owned(),
                        }),
                        file: None,
                        line: None,
                    })
                    .collect();
                let block = if items.is_empty() {
                    SurfaceBlock::Callout {
                        tone: Some("neutral".to_owned()),
                        title: Some(
                            binding
                                .title
                                .clone()
                                .unwrap_or_else(|| "性能验尸证据卡".to_owned()),
                        ),
                        body: "暂无性能验尸实测记录；可在「性能验尸台」发起本机环回接口压测或在体验对比台执行前端采样。".to_owned(),
                    }
                } else {
                    SurfaceBlock::List {
                        title: Some(
                            binding
                                .title
                                .clone()
                                .unwrap_or_else(|| "性能验尸证据卡".to_owned()),
                        ),
                        items,
                    }
                };
                (
                    vec![block],
                    json!({ "cardCount": cards.len(), "cards": cards }),
                )
            }
        };
        resolved_blocks.extend(blocks);
        binding_data.insert(binding.id.clone(), data);
    }

    resolved_blocks.extend(view.blocks.clone());

    ResolvedCustomView {
        view: view.clone(),
        resolved_at: now_iso(),
        resolved_blocks,
        binding_data,
    }
}

pub(crate) fn resolve_project_root_from_id(usage_dir: &Path, project_id: &str) -> Option<PathBuf> {
    let manual = read_saved_roots(&usage_dir.join("workspace-projects.json"));
    let inventory = read_saved_roots(&usage_dir.join("agent-projects.json"));
    let sessions = LedgerDb::query_project_session_cwds_readonly(usage_dir);
    for g in group_project_candidates(manual, inventory, sessions) {
        if project_id_for_key(&g.key) == project_id {
            return Some(g.dirs[0].dir.clone());
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_project_handoff_bundle(
    usage_dir: &Path,
    project_id: &str,
    project_name: &str,
    worktree_id: &str,
    worktree_path: &Path,
    session_key: Option<&str>,
    target_agent: Option<&str>,
    sections: Option<HandoffSections>,
    write_file: bool,
    markdown_override: Option<&str>,
) -> Result<HandoffBundle, String> {
    let (branch, head_sha, changed_files) = if worktree_path.is_dir() {
        let c = collect_worktree_changes(worktree_path, None);
        (c.branch, c.head_sha, c.changed_files)
    } else {
        (None, None, Vec::new())
    };
    let dirty_paths: Vec<String> = changed_files.iter().map(|(p, _)| p.clone()).collect();
    let contract = load_contract(usage_dir, project_id, worktree_id);
    let workspace_items = load_workspace_items(usage_dir, project_id);
    let lessons = match_lessons_for_project(usage_dir, Some(project_id), &dirty_paths, 8);

    let session_excerpt = session_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|sk| extract_session_handoff_excerpt(usage_dir, sk, None))
        .map(|ex| HandoffSessionExcerpt {
            session_key: ex.session_key,
            agent: ex.agent,
            title: ex.title,
            recent_user_intents: ex.recent_user_intents,
            latest_assistant_conclusion: ex.latest_assistant_conclusion,
            compact_text: ex.compact_text,
        });

    let mut bundle = build_handoff_bundle(HandoffBuildInput {
        project_id: project_id.to_owned(),
        project_name: project_name.to_owned(),
        project_root: display_path(worktree_path),
        worktree_id: worktree_id.to_owned(),
        branch,
        head_sha,
        dirty_files: changed_files,
        contract,
        workspace_items,
        lessons,
        session_excerpt,
        target_agent: target_agent.map(str::to_owned),
        sections: sections.unwrap_or_default(),
    });

    if let Some(custom_md) = markdown_override.map(str::trim).filter(|s| !s.is_empty()) {
        let safe_md = helm_agent_mesh::redact_secrets(custom_md);
        let char_count = safe_md.chars().count();
        bundle.char_count = char_count;
        bundle.estimated_tokens = ((char_count as f64) / 2.2).ceil() as usize;
        bundle.markdown = safe_md;
    }

    if write_file && worktree_path.is_dir() {
        let written = write_handoff_to_project(worktree_path, &bundle.markdown)?;
        bundle.written_path = Some(written);
    }

    Ok(bundle)
}
