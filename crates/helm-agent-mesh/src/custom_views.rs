//! Persistent, refreshable declarative Custom Views (`CustomViewSpec`) for Helm.
//!
//! Security & resource invariants:
//! - Active user/agent views are stored atomically with cross-process locking under
//!   `<usage_dir>/mesh/custom-views.json` (max 64 views, bounded by `MAX_MESH_JSON_BYTES`).
//! - Project-local `<project>/.helm/views.json` templates are discovered read-only as
//!   `imported = false, untrusted = true` and NEVER auto-activate until explicitly imported.
//! - Refresh intervals are clamped server-side to `>= 30` seconds (`<= 3600`).
//! - Zero raw HTML, zero arbitrary shell commands, zero raw CSS injection: only whitelisted
//!   built-in read-only data sources and `workspace_bus::SurfaceBlock` primitives.

use crate::models::now_iso;
use crate::store_io::{
    clamp_str, read_json_bounded, sanitize_safe_key, validate_safe_segment, with_file_lock,
    write_json_atomic, MAX_MESH_JSON_BYTES,
};
use crate::workspace_bus::{sanitize_blocks, SurfaceBlock, SurfacePageId, SurfaceSlot};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_CUSTOM_VIEWS: usize = 64;
const MAX_DATA_BINDINGS: usize = 8;
const MAX_PROJECT_TEMPLATE_BYTES: usize = 256 * 1024;
const MIN_REFRESH_INTERVAL_SEC: u32 = 30;
const MAX_REFRESH_INTERVAL_SEC: u32 = 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ViewScope {
    Global,
    #[default]
    Project,
}

impl ViewScope {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "global" | "all" => Self::Global,
            _ => Self::Project,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ViewMount {
    PageSlot {
        page: SurfacePageId,
        #[serde(default)]
        slot: SurfaceSlot,
    },
    StandaloneTab,
}

impl Default for ViewMount {
    fn default() -> Self {
        Self::StandaloneTab
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ViewRefreshMode {
    Manual,
    #[default]
    OnFocus,
    Interval,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewRefreshPolicy {
    #[serde(default)]
    pub mode: ViewRefreshMode,
    #[serde(default, alias = "interval_sec", skip_serializing_if = "Option::is_none")]
    pub interval_sec: Option<u32>,
}

impl Default for ViewRefreshPolicy {
    fn default() -> Self {
        Self {
            mode: ViewRefreshMode::OnFocus,
            interval_sec: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewDataSourceKind {
    ProjectsSummary,
    GitWorktrees,
    GovernanceStatus,
    WorkspaceItems,
    ContextHealth,
    RecentSessions,
    QuotaSummary,
    UsageWindow,
    Lessons,
    PerfEvidence,
}

impl ViewDataSourceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ProjectsSummary => "projects_summary",
            Self::GitWorktrees => "git_worktrees",
            Self::GovernanceStatus => "governance_status",
            Self::WorkspaceItems => "workspace_items",
            Self::ContextHealth => "context_health",
            Self::RecentSessions => "recent_sessions",
            Self::QuotaSummary => "quota_summary",
            Self::UsageWindow => "usage_window",
            Self::Lessons => "lessons",
            Self::PerfEvidence => "perf_evidence",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewDataBinding {
    #[serde(default)]
    pub id: String,
    pub source: ViewDataSourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(default, alias = "scope_project_id", skip_serializing_if = "Option::is_none")]
    pub scope_project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomViewSpec {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default = "default_view_icon")]
    pub icon: String,
    #[serde(default)]
    pub scope: ViewScope,
    #[serde(default, alias = "project_id", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default = "default_source_agent", alias = "source_agent")]
    pub source_agent: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, alias = "pending_confirm")]
    pub pending_confirm: bool,
    #[serde(default = "default_true")]
    pub imported: bool,
    #[serde(default)]
    pub untrusted: bool,
    #[serde(default)]
    pub mount: ViewMount,
    #[serde(default)]
    pub refresh: ViewRefreshPolicy,
    #[serde(default, alias = "data_sources")]
    pub data_sources: Vec<ViewDataBinding>,
    #[serde(default)]
    pub blocks: Vec<SurfaceBlock>,
    #[serde(default, alias = "created_at")]
    pub created_at: String,
    #[serde(default, alias = "updated_at")]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertCustomViewInput {
    #[serde(default)]
    pub id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub scope: Option<ViewScope>,
    #[serde(default, alias = "project_id")]
    pub project_id: Option<String>,
    #[serde(default, alias = "source_agent")]
    pub source_agent: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
    /// When omitted on a newly created view from an external agent, defaults to `true`.
    #[serde(default, alias = "pending_confirm")]
    pub pending_confirm: Option<bool>,
    #[serde(default)]
    pub mount: Option<ViewMount>,
    #[serde(default)]
    pub refresh: Option<ViewRefreshPolicy>,
    #[serde(default, alias = "data_sources")]
    pub data_sources: Vec<ViewDataBinding>,
    #[serde(default)]
    pub blocks: Vec<SurfaceBlock>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CustomViewsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    views: Vec<CustomViewSpec>,
}

fn default_view_icon() -> String {
    "layout-dashboard".to_owned()
}

fn default_source_agent() -> String {
    "agent".to_owned()
}

fn default_true() -> bool {
    true
}

pub fn sanitize_view_icon(raw: Option<&str>) -> String {
    let norm = raw
        .unwrap_or("layout-dashboard")
        .trim()
        .to_ascii_lowercase();
    match norm.as_str() {
        "layout-dashboard"
        | "checklist"
        | "shield-check"
        | "cpu"
        | "git-branch"
        | "sparkles"
        | "alert-triangle"
        | "activity"
        | "book"
        | "terminal"
        | "gauge"
        | "layers" => norm,
        _ => "layout-dashboard".to_owned(),
    }
}

pub fn sanitize_refresh_policy(policy: ViewRefreshPolicy) -> ViewRefreshPolicy {
    match policy.mode {
        ViewRefreshMode::Interval => {
            let clamped = policy
                .interval_sec
                .unwrap_or(60)
                .clamp(MIN_REFRESH_INTERVAL_SEC, MAX_REFRESH_INTERVAL_SEC);
            ViewRefreshPolicy {
                mode: ViewRefreshMode::Interval,
                interval_sec: Some(clamped),
            }
        }
        other => ViewRefreshPolicy {
            mode: other,
            interval_sec: None,
        },
    }
}

fn sanitize_bindings(bindings: Vec<ViewDataBinding>) -> Vec<ViewDataBinding> {
    bindings
        .into_iter()
        .take(MAX_DATA_BINDINGS)
        .enumerate()
        .map(|(idx, mut b)| {
            let fallback_id = format!("ds-{}-{}", idx + 1, b.source.as_str());
            let clean_id = b.id.trim();
            b.id = if clean_id.is_empty() {
                fallback_id
            } else {
                sanitize_safe_key(clean_id)
            };
            b.title = b
                .title
                .map(|t| clamp_str(t.trim().to_owned(), 160))
                .filter(|t| !t.is_empty());
            b.limit = b.limit.map(|n| n.clamp(1, 30));
            b.scope_project_id = b
                .scope_project_id
                .and_then(|pid| validate_safe_segment(&pid, true).ok());
            b
        })
        .collect()
}

pub fn custom_views_path(usage_dir: &Path) -> PathBuf {
    usage_dir.join("mesh").join("custom-views.json")
}

fn load_file_locked(usage_dir: &Path) -> CustomViewsFile {
    read_json_bounded(&custom_views_path(usage_dir), MAX_MESH_JSON_BYTES, true)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn save_file_locked(usage_dir: &Path, mut file: CustomViewsFile) -> Result<(), String> {
    file.version = 1;
    file.views.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.pending_confirm.cmp(&a.pending_confirm))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    if file.views.len() > MAX_CUSTOM_VIEWS {
        file.views.truncate(MAX_CUSTOM_VIEWS);
    }
    write_json_atomic(&custom_views_path(usage_dir), &file)
}

fn next_view_id(title: &str, existing: &[CustomViewSpec]) -> String {
    let base = sanitize_safe_key(title);
    let stem = if base.is_empty() {
        "custom-view".to_owned()
    } else {
        format!("view-{base}")
    };
    let candidate = clamp_str(stem.clone(), 64).trim_end_matches('…').to_owned();
    if !existing.iter().any(|v| v.id == candidate) {
        return candidate;
    }
    for seq in 2..=999 {
        let next = format!("{candidate}-{seq}");
        if !existing.iter().any(|v| v.id == next) {
            return next;
        }
    }
    format!("view-{}", chrono::Utc::now().timestamp_millis())
}

pub fn load_custom_views(usage_dir: &Path, project_id: Option<&str>) -> Vec<CustomViewSpec> {
    let file = load_file_locked(usage_dir);
    let mut views = file.views;
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        views.retain(|v| v.scope == ViewScope::Global || v.project_id.as_deref() == Some(pid));
    }
    views
}

pub fn get_custom_view(usage_dir: &Path, id: &str) -> Option<CustomViewSpec> {
    let target = id.trim();
    if target.is_empty() {
        return None;
    }
    load_file_locked(usage_dir)
        .views
        .into_iter()
        .find(|v| v.id == target)
}

pub fn upsert_custom_view(
    usage_dir: &Path,
    input: UpsertCustomViewInput,
) -> Result<CustomViewSpec, String> {
    let title = clamp_str(input.title.trim().to_owned(), 140);
    if title.is_empty() {
        return Err("VIEW_TITLE_REQUIRED".to_owned());
    }
    let path = custom_views_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let now = now_iso();
        let resolved_id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => validate_safe_segment(raw, true)
                .unwrap_or_else(|_| sanitize_safe_key(raw)),
            None => next_view_id(&title, &file.views),
        };
        let existing_idx = file.views.iter().position(|v| v.id == resolved_id);
        let existing = existing_idx.map(|idx| file.views[idx].clone());

        let requested_scope = input
            .scope
            .or_else(|| existing.as_ref().map(|e| e.scope))
            .unwrap_or_else(|| {
                if input.project_id.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                    ViewScope::Project
                } else {
                    ViewScope::Global
                }
            });
        let project_id = if requested_scope == ViewScope::Global {
            None
        } else {
            input
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|p| validate_safe_segment(p, true).ok())
                .or_else(|| existing.as_ref().and_then(|e| e.project_id.clone()))
        };
        // Never persist an orphan `scope=project` view without a valid `project_id`.
        let scope = if project_id.is_none() {
            ViewScope::Global
        } else {
            requested_scope
        };

        let source_agent = input
            .source_agent
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| clamp_str(s.to_owned(), 48))
            .or_else(|| existing.as_ref().map(|e| e.source_agent.clone()))
            .unwrap_or_else(default_source_agent);

        let pending_confirm = match input.pending_confirm {
            Some(v) => v,
            None => match existing.as_ref() {
                Some(prev) => prev.pending_confirm,
                None => !source_agent.eq_ignore_ascii_case("user"),
            },
        };

        let spec = CustomViewSpec {
            id: resolved_id,
            title,
            description: input
                .description
                .map(|d| clamp_str(d.trim().to_owned(), 320))
                .filter(|d| !d.is_empty())
                .or_else(|| existing.as_ref().and_then(|e| e.description.clone())),
            icon: sanitize_view_icon(
                input
                    .icon
                    .as_deref()
                    .or_else(|| existing.as_ref().map(|e| e.icon.as_str())),
            ),
            scope,
            project_id,
            source_agent,
            pinned: input
                .pinned
                .unwrap_or_else(|| existing.as_ref().map(|e| e.pinned).unwrap_or(false)),
            pending_confirm,
            imported: true,
            untrusted: false,
            mount: input
                .mount
                .or_else(|| existing.as_ref().map(|e| e.mount.clone()))
                .unwrap_or_default(),
            refresh: sanitize_refresh_policy(
                input
                    .refresh
                    .or_else(|| existing.as_ref().map(|e| e.refresh.clone()))
                    .unwrap_or_default(),
            ),
            data_sources: sanitize_bindings(input.data_sources),
            blocks: sanitize_blocks(input.blocks),
            created_at: existing
                .as_ref()
                .map(|e| e.created_at.clone())
                .unwrap_or_else(|| now.clone()),
            updated_at: now,
        };

        if let Some(idx) = existing_idx {
            file.views[idx] = spec.clone();
        } else {
            if file.views.len() >= MAX_CUSTOM_VIEWS {
                return Err("VIEW_LIMIT_REACHED".to_owned());
            }
            file.views.push(spec.clone());
        }
        save_file_locked(usage_dir, file)?;
        Ok(spec)
    })
}

pub fn delete_custom_view(usage_dir: &Path, id: &str) -> Result<bool, String> {
    let target = id.trim();
    if target.is_empty() {
        return Err("VIEW_ID_REQUIRED".to_owned());
    }
    let path = custom_views_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let before = file.views.len();
        file.views.retain(|v| v.id != target);
        let removed = file.views.len() != before;
        if removed {
            save_file_locked(usage_dir, file)?;
        }
        Ok(removed)
    })
}

pub fn set_custom_view_pin(
    usage_dir: &Path,
    id: &str,
    pinned: bool,
) -> Result<CustomViewSpec, String> {
    let target = id.trim();
    let path = custom_views_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let Some(view) = file.views.iter_mut().find(|v| v.id == target) else {
            return Err(format!("VIEW_NOT_FOUND:{target}"));
        };
        view.pinned = pinned;
        view.updated_at = now_iso();
        let out = view.clone();
        save_file_locked(usage_dir, file)?;
        Ok(out)
    })
}

pub fn confirm_custom_view(
    usage_dir: &Path,
    id: &str,
    pin: Option<bool>,
) -> Result<CustomViewSpec, String> {
    let target = id.trim();
    let path = custom_views_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let Some(view) = file.views.iter_mut().find(|v| v.id == target) else {
            return Err(format!("VIEW_NOT_FOUND:{target}"));
        };
        view.pending_confirm = false;
        if let Some(p) = pin {
            view.pinned = p;
        }
        view.updated_at = now_iso();
        let out = view.clone();
        save_file_locked(usage_dir, file)?;
        Ok(out)
    })
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ProjectViewsDoc {
    Wrapped { views: Vec<UpsertCustomViewInput> },
    Array(Vec<UpsertCustomViewInput>),
}

/// Read-only discovery of `<project>/.helm/views.json` templates.
/// Returned specs are marked `imported = false, untrusted = true` and are NEVER activated automatically.
pub fn discover_project_view_templates(
    project_root: &Path,
    project_id: &str,
    existing_active: &[CustomViewSpec],
) -> Vec<CustomViewSpec> {
    let file_path = project_root.join(".helm").join("views.json");
    let Ok(meta) = fs::symlink_metadata(&file_path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_PROJECT_TEMPLATE_BYTES as u64 {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(&file_path) else {
        return Vec::new();
    };
    let parsed: ProjectViewsDoc = match serde_json::from_str(raw.strip_prefix('\u{feff}').unwrap_or(&raw)) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let inputs = match parsed {
        ProjectViewsDoc::Wrapped { views } => views,
        ProjectViewsDoc::Array(views) => views,
    };

    let mut out = Vec::new();
    for input in inputs.into_iter().take(16) {
        let title = clamp_str(input.title.trim().to_owned(), 140);
        if title.is_empty() {
            continue;
        }
        let id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw_id) => validate_safe_segment(raw_id, true)
                .unwrap_or_else(|_| sanitize_safe_key(raw_id)),
            None => format!("tpl-{}", sanitize_safe_key(&title)),
        };
        if existing_active.iter().any(|v| v.id == id) {
            continue;
        }
        out.push(CustomViewSpec {
            id,
            title,
            description: input
                .description
                .map(|d| clamp_str(d.trim().to_owned(), 320))
                .filter(|d| !d.is_empty()),
            icon: sanitize_view_icon(input.icon.as_deref()),
            scope: ViewScope::Project,
            project_id: Some(project_id.to_owned()),
            source_agent: "project-template".to_owned(),
            pinned: false,
            pending_confirm: true,
            imported: false,
            untrusted: true,
            mount: input.mount.unwrap_or_default(),
            refresh: sanitize_refresh_policy(input.refresh.unwrap_or_default()),
            data_sources: sanitize_bindings(input.data_sources),
            blocks: sanitize_blocks(input.blocks),
            created_at: String::new(),
            updated_at: String::new(),
        });
    }
    out
}

pub fn import_project_view_template(
    usage_dir: &Path,
    project_root: &Path,
    project_id: &str,
    template_id: &str,
) -> Result<CustomViewSpec, String> {
    let active = load_custom_views(usage_dir, None);
    let templates = discover_project_view_templates(project_root, project_id, &active);
    let Some(tpl) = templates.into_iter().find(|t| t.id == template_id.trim()) else {
        return Err(format!("VIEW_TEMPLATE_NOT_FOUND:{template_id}"));
    };
    upsert_custom_view(
        usage_dir,
        UpsertCustomViewInput {
            id: Some(tpl.id),
            title: tpl.title,
            description: tpl.description,
            icon: Some(tpl.icon),
            scope: Some(ViewScope::Project),
            project_id: Some(project_id.to_owned()),
            source_agent: Some("project-template".to_owned()),
            pinned: Some(false),
            pending_confirm: Some(false),
            mount: Some(tpl.mount),
            refresh: Some(tpl.refresh),
            data_sources: tpl.data_sources,
            blocks: tpl.blocks,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_bus::{mesh_data_revision_stamp, ProgressItemDatum};
    use tempfile::tempdir;

    #[test]
    fn custom_views_clamp_refresh_interval_confirm_pin_and_bump_revision() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        fs::create_dir_all(&usage).unwrap();

        let rev_before = mesh_data_revision_stamp(&usage);
        let created = upsert_custom_view(
            &usage,
            UpsertCustomViewInput {
                id: Some("release-watch".to_owned()),
                title: "发布状态看板".to_owned(),
                description: Some("实时跟踪工作树与检查门禁".to_owned()),
                icon: Some("unknown-bad-icon".to_owned()),
                scope: Some(ViewScope::Project),
                project_id: Some("proj-helm".to_owned()),
                source_agent: Some("claude".to_owned()),
                refresh: Some(ViewRefreshPolicy {
                    mode: ViewRefreshMode::Interval,
                    interval_sec: Some(5), // must clamp to 30
                }),
                data_sources: vec![ViewDataBinding {
                    id: "".to_owned(),
                    source: ViewDataSourceKind::GovernanceStatus,
                    title: Some("门禁概览".to_owned()),
                    limit: Some(5),
                    scope_project_id: None,
                }],
                blocks: vec![
                    SurfaceBlock::ProgressList {
                        title: Some("阶段完成度".to_owned()),
                        items: vec![ProgressItemDatum {
                            label: "P1-B".to_owned(),
                            value_label: Some("80%".to_owned()),
                            percent: 150.0, // clamped to 100
                            tone: Some("ok".to_owned()),
                            detail: None,
                        }],
                    },
                    SurfaceBlock::Callout {
                        title: Some("提示".to_owned()),
                        body: "失焦自动暂停轮询".to_owned(),
                        tone: Some("info".to_owned()),
                    },
                ],
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(sanitize_view_icon(None), "layout-dashboard");
        assert_eq!(created.icon, "layout-dashboard");
        assert!(created.pending_confirm);
        assert_eq!(created.refresh.interval_sec, Some(30));
        if let SurfaceBlock::ProgressList { items, .. } = &created.blocks[0] {
            assert_eq!(items[0].percent, 100.0);
        } else {
            panic!("expected ProgressList block");
        }
        assert_ne!(mesh_data_revision_stamp(&usage), rev_before);

        let confirmed = confirm_custom_view(&usage, "release-watch", Some(true)).unwrap();
        assert!(!confirmed.pending_confirm);
        assert!(confirmed.pinned);

        let removed = delete_custom_view(&usage, "release-watch").unwrap();
        assert!(removed);
        assert!(load_custom_views(&usage, None).is_empty());
    }

    #[test]
    fn project_views_json_stays_untrusted_until_explicit_import() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&usage).unwrap();
        fs::create_dir_all(repo.join(".helm")).unwrap();
        fs::write(
            repo.join(".helm").join("views.json"),
            r#"{"views":[{"id":"team-qa","title":"团队体验巡检","icon":"shield-check","dataSources":[{"source":"git_worktrees"}]}]}"#,
        )
        .unwrap();

        assert!(load_custom_views(&usage, Some("proj-1")).is_empty());
        let templates = discover_project_view_templates(&repo, "proj-1", &[]);
        assert_eq!(templates.len(), 1);
        assert!(!templates[0].imported);
        assert!(templates[0].untrusted);

        let imported = import_project_view_template(&usage, &repo, "proj-1", "team-qa").unwrap();
        assert!(imported.imported);
        assert!(!imported.untrusted);
        assert!(!imported.pending_confirm);
        assert_eq!(load_custom_views(&usage, Some("proj-1")).len(), 1);
    }
}
