//! Phase 2: Experience Compare Studio — before/after local preview sessions,
//! visual click-to-annotate findings routed directly to Agents, and one-click
//! rejection promotion into Project Lessons Memory.
//!
//! Strictly acyclic within `helm-agent-mesh` (depends only on `models`, `store_io`,
//! `workspace_bus`, and `lessons`) and enforces localhost-only URL hygiene.

use crate::lessons::{add_lesson, AddLessonInput, LessonCategory, LessonEntry, LessonScope};
use crate::models::now_iso;
use crate::store_io::{
    read_json_bounded, sanitize_safe_key, validate_safe_segment, with_file_lock,
    write_json_atomic, MAX_MESH_JSON_BYTES,
};
use crate::workspace_bus::{
    load_workspace_items, upsert_workspace_item, FindingPayload, SurfacePageId, SurfaceSlot,
    UpsertWorkspaceInput, WorkspaceItem, WorkspaceItemKind, WorkspaceItemStatus, WorkspacePriority,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const COMPARE_SESSIONS_FILE: &str = "compare-sessions.json";
const MAX_COMPARE_SESSIONS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CompareViewportPreset {
    #[default]
    #[serde(rename = "desktop_1440", alias = "desktop1440")]
    Desktop1440,
    #[serde(rename = "laptop_1280", alias = "laptop1280")]
    Laptop1280,
    #[serde(rename = "mobile_390", alias = "mobile390")]
    Mobile390,
    #[serde(rename = "fluid")]
    Fluid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompareLayoutMode {
    #[default]
    Split,
    Curtain,
    Single,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareSessionSpec {
    pub id: String,
    pub project_id: String,
    pub title: String,
    #[serde(default = "default_before_label")]
    pub before_label: String,
    #[serde(default = "default_after_label")]
    pub after_label: String,
    /// Optional local preview URL (strictly localhost / 127.0.0.1 / [::1]). None uses built-in sandbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_url: Option<String>,
    #[serde(default)]
    pub viewport_preset: CompareViewportPreset,
    #[serde(default)]
    pub layout_mode: CompareLayoutMode,
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f64,
    #[serde(default = "default_true")]
    pub sync_scroll: bool,
    #[serde(default)]
    pub sync_click: bool,
    #[serde(default = "default_source_agent")]
    pub source_agent: String,
    pub created_at: String,
    pub updated_at: String,
}

fn default_before_label() -> String {
    "改前基线".to_owned()
}
fn default_after_label() -> String {
    "改后新版本".to_owned()
}
fn default_playback_rate() -> f64 {
    1.0
}
fn default_true() -> bool {
    true
}
fn default_source_agent() -> String {
    "user".to_owned()
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertCompareSessionInput {
    pub id: Option<String>,
    #[serde(alias = "project_id")]
    pub project_id: String,
    pub title: Option<String>,
    #[serde(alias = "before_label")]
    pub before_label: Option<String>,
    #[serde(alias = "after_label")]
    pub after_label: Option<String>,
    #[serde(alias = "before_url")]
    pub before_url: Option<String>,
    #[serde(alias = "after_url")]
    pub after_url: Option<String>,
    #[serde(alias = "viewport_preset")]
    pub viewport_preset: Option<CompareViewportPreset>,
    #[serde(alias = "layout_mode")]
    pub layout_mode: Option<CompareLayoutMode>,
    #[serde(alias = "playback_rate")]
    pub playback_rate: Option<f64>,
    #[serde(alias = "sync_scroll")]
    pub sync_scroll: Option<bool>,
    #[serde(alias = "sync_click")]
    pub sync_click: Option<bool>,
    #[serde(alias = "source_agent")]
    pub source_agent: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompareSessionsFile {
    #[serde(default = "default_schema_ver")]
    version: u32,
    #[serde(default)]
    sessions: Vec<CompareSessionSpec>,
}

fn default_schema_ver() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualAnnotationInput {
    #[serde(alias = "project_id")]
    pub project_id: String,
    #[serde(alias = "worktree_id")]
    pub worktree_id: Option<String>,
    #[serde(alias = "session_id")]
    pub session_id: Option<String>,
    pub side: Option<String>,
    pub title: Option<String>,
    pub note: String,
    pub expected: Option<String>,
    pub category: Option<String>,
    pub selector: Option<String>,
    #[serde(default, alias = "component_stack")]
    pub component_stack: Vec<String>,
    pub viewport: Option<String>,
    #[serde(alias = "before_after_ref")]
    pub before_after_ref: Option<String>,
    #[serde(alias = "animation_timestamp_ms")]
    pub animation_timestamp_ms: Option<u64>,
    #[serde(alias = "playback_rate")]
    pub playback_rate: Option<f64>,
    #[serde(alias = "computed_summary")]
    pub computed_summary: Option<String>,
    #[serde(default, alias = "record_lesson")]
    pub record_lesson: bool,
    #[serde(alias = "lesson_rule")]
    pub lesson_rule: Option<String>,
    #[serde(alias = "source_agent")]
    pub source_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualAnnotationResult {
    pub finding: WorkspaceItem,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lesson: Option<LessonEntry>,
    pub agent_prompt: String,
}

fn clamp_str(s: String, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s;
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Strictly allows only loopback local dev-server URLs (`http://127.0.0.1:*`,
/// `http://localhost:*`, `https://localhost:*`, `http://[::1]:*`).
/// Rejects remote origins, `file://`, `javascript:`, credentials in URL, or control chars.
pub fn validate_local_preview_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("PREVIEW_URL_EMPTY".to_owned());
    }
    if trimmed.len() > 512 || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("PREVIEW_URL_INVALID_CHARS".to_owned());
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("https://") {
        r
    } else {
        return Err("PREVIEW_URL_ONLY_HTTP_LOCALHOST".to_owned());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("PREVIEW_URL_AUTHORITY_REJECTED".to_owned());
    }
    let port_part = if let Some(after_v6) = authority.strip_prefix("[::1]") {
        if after_v6.is_empty() {
            None
        } else if let Some(p) = after_v6.strip_prefix(':') {
            Some(p)
        } else {
            return Err("PREVIEW_URL_NON_LOOPBACK_REJECTED".to_owned());
        }
    } else if let Some((host, p)) = authority.split_once(':') {
        if host != "127.0.0.1" && host != "localhost" {
            return Err("PREVIEW_URL_NON_LOOPBACK_REJECTED".to_owned());
        }
        Some(p)
    } else {
        if authority != "127.0.0.1" && authority != "localhost" {
            return Err("PREVIEW_URL_NON_LOOPBACK_REJECTED".to_owned());
        }
        None
    };
    if let Some(p_str) = port_part {
        let port = p_str
            .parse::<u16>()
            .map_err(|_| "PREVIEW_URL_INVALID_PORT".to_owned())?;
        if port == 0 {
            return Err("PREVIEW_URL_INVALID_PORT".to_owned());
        }
    }
    Ok(trimmed.to_owned())
}

pub fn sanitize_playback_rate(rate: f64) -> f64 {
    if !rate.is_finite() {
        return 1.0;
    }
    // Snap/clamp to safe inspection range 0.1x..=2.0x
    let clamped = rate.clamp(0.1, 2.0);
    (clamped * 100.0).round() / 100.0
}

pub fn compare_sessions_path(usage_dir: &Path) -> PathBuf {
    usage_dir.join("mesh").join(COMPARE_SESSIONS_FILE)
}

fn load_file_locked(usage_dir: &Path) -> CompareSessionsFile {
    let path = compare_sessions_path(usage_dir);
    read_json_bounded::<CompareSessionsFile>(&path, MAX_MESH_JSON_BYTES, true)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn load_compare_sessions(usage_dir: &Path, project_id: Option<&str>) -> Vec<CompareSessionSpec> {
    let mut list = load_file_locked(usage_dir).sessions;
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        list.retain(|s| s.project_id == pid);
    }
    list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    list
}

pub fn upsert_compare_session(
    usage_dir: &Path,
    input: UpsertCompareSessionInput,
) -> Result<CompareSessionSpec, String> {
    let pid = validate_safe_segment(input.project_id.trim(), true)?;
    let before_url = match input.before_url.as_deref().map(str::trim) {
        Some("") | None => None,
        Some(u) => Some(validate_local_preview_url(u)?),
    };
    let after_url = match input.after_url.as_deref().map(str::trim) {
        Some("") | None => None,
        Some(u) => Some(validate_local_preview_url(u)?),
    };

    let path = compare_sessions_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let now = now_iso();
        let resolved_id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => validate_safe_segment(raw, true)
                .unwrap_or_else(|_| sanitize_safe_key(raw)),
            None => {
                let base = format!("cmp-{}", sanitize_safe_key(&pid));
                let mut candidate = base.clone();
                let mut n = 2usize;
                while file.sessions.iter().any(|s| s.id == candidate) {
                    candidate = format!("{base}-{n}");
                    n += 1;
                }
                candidate
            }
        };
        let existing_idx = file.sessions.iter().position(|s| s.id == resolved_id);
        let existing = existing_idx.map(|idx| file.sessions[idx].clone());

        let title = input
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| clamp_str(s.to_owned(), 96))
            .or_else(|| existing.as_ref().map(|e| e.title.clone()))
            .unwrap_or_else(|| "改前 / 改后体验对比".to_owned());

        let spec = CompareSessionSpec {
            id: resolved_id,
            project_id: pid,
            title,
            before_label: input
                .before_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| clamp_str(s.to_owned(), 48))
                .or_else(|| existing.as_ref().map(|e| e.before_label.clone()))
                .unwrap_or_else(default_before_label),
            after_label: input
                .after_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| clamp_str(s.to_owned(), 48))
                .or_else(|| existing.as_ref().map(|e| e.after_label.clone()))
                .unwrap_or_else(default_after_label),
            before_url: if input.before_url.is_some() {
                before_url
            } else {
                existing.as_ref().and_then(|e| e.before_url.clone())
            },
            after_url: if input.after_url.is_some() {
                after_url
            } else {
                existing.as_ref().and_then(|e| e.after_url.clone())
            },
            viewport_preset: input
                .viewport_preset
                .or_else(|| existing.as_ref().map(|e| e.viewport_preset))
                .unwrap_or_default(),
            layout_mode: input
                .layout_mode
                .or_else(|| existing.as_ref().map(|e| e.layout_mode))
                .unwrap_or_default(),
            playback_rate: sanitize_playback_rate(
                input
                    .playback_rate
                    .or_else(|| existing.as_ref().map(|e| e.playback_rate))
                    .unwrap_or(1.0),
            ),
            sync_scroll: input
                .sync_scroll
                .or_else(|| existing.as_ref().map(|e| e.sync_scroll))
                .unwrap_or(true),
            sync_click: input
                .sync_click
                .or_else(|| existing.as_ref().map(|e| e.sync_click))
                .unwrap_or(false),
            source_agent: input
                .source_agent
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| clamp_str(s.to_owned(), 48))
                .or_else(|| existing.as_ref().map(|e| e.source_agent.clone()))
                .unwrap_or_else(default_source_agent),
            created_at: existing
                .as_ref()
                .map(|e| e.created_at.clone())
                .unwrap_or_else(|| now.clone()),
            updated_at: now,
        };

        if let Some(idx) = existing_idx {
            file.sessions[idx] = spec.clone();
        } else {
            file.sessions.insert(0, spec.clone());
            if file.sessions.len() > MAX_COMPARE_SESSIONS {
                file.sessions.truncate(MAX_COMPARE_SESSIONS);
            }
        }
        write_json_atomic(&path, &file)?;
        Ok(spec)
    })
}

pub fn delete_compare_session(usage_dir: &Path, session_id: &str) -> Result<bool, String> {
    let safe_id = validate_safe_segment(session_id.trim(), true)?;
    let path = compare_sessions_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let before = file.sessions.len();
        file.sessions.retain(|s| s.id != safe_id);
        let removed = file.sessions.len() != before;
        if removed {
            write_json_atomic(&path, &file)?;
        }
        Ok(removed)
    })
}

fn infer_lesson_category(raw_cat: Option<&str>, note: &str, has_anim_ts: bool) -> LessonCategory {
    if let Some(s) = raw_cat.map(str::trim).filter(|s| !s.is_empty()) {
        return LessonCategory::parse_loose(s);
    }
    let lower = note.to_ascii_lowercase();
    if has_anim_ts
        || lower.contains("动效")
        || lower.contains("动画")
        || lower.contains("弹簧")
        || lower.contains("抖动")
        || lower.contains("卡顿")
        || lower.contains("spring")
        || lower.contains("motion")
    {
        LessonCategory::Motion
    } else {
        LessonCategory::Ui
    }
}

/// Captures a human visual annotation from the Experience Compare Studio, publishes it as a
/// high-signal structured `Finding` in the Agent Workspace Bus, optionally promotes it to the
/// Project Lessons Memory, and returns a crisp copy-ready directive for the active coding Agent.
pub fn submit_visual_annotation(
    usage_dir: &Path,
    input: VisualAnnotationInput,
) -> Result<VisualAnnotationResult, String> {
    let pid = validate_safe_segment(input.project_id.trim(), true)?;
    let note = clamp_str(input.note.trim().to_owned(), 600);
    if note.is_empty() {
        return Err("ANNOTATION_NOTE_REQUIRED".to_owned());
    }

    let selector = input
        .selector
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clamp_str(s.to_owned(), 260));
    let component_stack: Vec<String> = input
        .component_stack
        .into_iter()
        .map(|s| clamp_str(s.trim().to_owned(), 64))
        .filter(|s| !s.is_empty())
        .take(8)
        .collect();
    let viewport = input
        .viewport
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clamp_str(s.to_owned(), 64));
    let before_after_ref = input
        .before_after_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clamp_str(s.to_owned(), 180))
        .or_else(|| input.session_id.clone());
    let expected = input
        .expected
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clamp_str(s.to_owned(), 360));
    let computed_summary = input
        .computed_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clamp_str(s.to_owned(), 240));

    let lesson_cat = infer_lesson_category(
        input.category.as_deref(),
        &note,
        input.animation_timestamp_ms.is_some(),
    );
    let finding_category = match lesson_cat {
        LessonCategory::Motion => "motion",
        _ => "ui",
    };

    let mut observed = note.clone();
    if let Some(ref comp) = computed_summary {
        observed = format!("{observed}\n[实测样式] {comp}");
    }

    let promoted_lesson = if input.record_lesson {
        let rule_text = input
            .lesson_rule
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_owned())
            .or_else(|| expected.clone())
            .unwrap_or_else(|| format!("避免出现「{}」", clamp_str(note.clone(), 120)));
        let mut triggers: Vec<String> = Vec::new();
        if let Some(top_comp) = component_stack.first() {
            triggers.push(top_comp.clone());
        }
        if let Some(ref sel) = selector {
            if let Some(token) = sel.split([' ', '>', ':']).next().filter(|s| s.len() >= 3) {
                triggers.push(token.to_owned());
            }
        }
        Some(add_lesson(
            usage_dir,
            AddLessonInput {
                id: None,
                scope: Some(LessonScope::Project),
                project_id: Some(pid.clone()),
                category: Some(lesson_cat),
                trigger_paths: triggers,
                symptom: note.clone(),
                rule: rule_text,
                source_agent: input.source_agent.clone().or_else(|| Some("user".to_owned())),
                source_session: input.session_id.clone(),
            },
        )?)
    } else {
        None
    };

    let side_prefix = match input.side.as_deref() {
        Some("before") => "[改前] ",
        Some("after") => "[改后] ",
        _ => "",
    };
    let title = input
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clamp_str(s.to_owned(), 110))
        .unwrap_or_else(|| {
            let anchor = component_stack
                .first()
                .map(|c| format!("<{c}> "))
                .or_else(|| selector.as_ref().map(|s| format!("`{}` ", clamp_str(s.clone(), 36))))
                .unwrap_or_default();
            clamp_str(format!("{side_prefix}{anchor}{note}"), 110)
        });

    let finding = upsert_workspace_item(
        usage_dir,
        UpsertWorkspaceInput {
            id: None,
            project_id: pid.clone(),
            project_name: None,
            worktree_id: input.worktree_id.clone(),
            target_page: Some(SurfacePageId::ProjectsBoard),
            slot: Some(SurfaceSlot::Main),
            kind: Some(WorkspaceItemKind::Finding),
            title: title.clone(),
            summary: Some(clamp_str(note.clone(), 200)),
            status: Some(WorkspaceItemStatus::Active),
            priority: Some(WorkspacePriority::P1),
            source_agent: input
                .source_agent
                .clone()
                .unwrap_or_else(|| "compare-studio".to_owned()),
            session_ref: input.session_id.clone(),
            tags: vec![
                "visual-annotation".to_owned(),
                finding_category.to_owned(),
            ],
            pinned: Some(false),
            order: None,
            finding: Some(FindingPayload {
                category: Some(finding_category.to_owned()),
                file: None,
                line: None,
                observed: Some(observed.clone()),
                expected: expected.clone(),
                suggested_fix: None,
                selector: selector.clone(),
                component_stack: component_stack.clone(),
                viewport: viewport.clone(),
                before_after_ref: before_after_ref.clone(),
                animation_timestamp_ms: input.animation_timestamp_ms,
                playback_rate: input.playback_rate.map(sanitize_playback_rate),
                promoted_lesson_id: promoted_lesson.as_ref().map(|l| l.id.clone()),
            }),
            plan: None,
            decision: None,
            consensus: None,
            todo: None,
            blocks: Vec::new(),
        },
    )?;

    let mut prompt = format!(
        "请根据我在 Helm 体验对比台点选标记的视觉问题进行精准修复（Finding ID: `{}`）：\n- 问题描述：{}",
        finding.id, note
    );
    if let Some(ref exp) = expected {
        prompt.push_str(&format!("\n- 期望表现：{exp}"));
    }
    if let Some(ref sel) = selector {
        prompt.push_str(&format!("\n- DOM 选择器：`{sel}`"));
    }
    if !component_stack.is_empty() {
        prompt.push_str(&format!("\n- 组件层级：`{}`", component_stack.join(" > ")));
    }
    if let Some(ref vp) = viewport {
        prompt.push_str(&format!("\n- 视口与主题：{vp}"));
    }
    if let Some(ts) = input.animation_timestamp_ms {
        let rate = input.playback_rate.map(sanitize_playback_rate).unwrap_or(1.0);
        prompt.push_str(&format!("\n- 动效定格时刻：{ts}ms（倍速 {rate}x）"));
    }
    if let Some(ref comp) = computed_summary {
        prompt.push_str(&format!("\n- 实测计算样式：{comp}"));
    }
    prompt.push_str("\n修复后请通过 `helm_workspace_resolve` 将该 Finding 标为 `resolved`，并在真浏览器复核无回归。");

    Ok(VisualAnnotationResult {
        finding,
        lesson: promoted_lesson,
        agent_prompt: prompt,
    })
}

/// One-click promotion of any existing visual or code review `Finding` into Project Lessons Memory.
pub fn promote_finding_to_lesson(
    usage_dir: &Path,
    project_id: &str,
    item_id: &str,
    category_override: Option<LessonCategory>,
    rule_override: Option<&str>,
) -> Result<(WorkspaceItem, LessonEntry), String> {
    let pid = validate_safe_segment(project_id.trim(), true)?;
    let items = load_workspace_items(usage_dir, &pid);
    let existing = items
        .into_iter()
        .find(|i| i.id == item_id)
        .ok_or_else(|| format!("WORKSPACE_ITEM_NOT_FOUND:{item_id}"))?;

    let fp = existing.finding.clone().unwrap_or_default();
    let symptom = fp
        .observed
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| existing.title.clone());
    let rule = rule_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| fp.suggested_fix.clone().filter(|s| !s.trim().is_empty()))
        .or_else(|| fp.expected.clone().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| format!("避免再次出现：{}", existing.title));

    let category = category_override.unwrap_or_else(|| {
        infer_lesson_category(
            fp.category.as_deref(),
            &symptom,
            fp.animation_timestamp_ms.is_some(),
        )
    });

    let mut trigger_paths = Vec::new();
    if let Some(ref f) = fp.file {
        if !f.trim().is_empty() {
            trigger_paths.push(f.clone());
        }
    }
    if let Some(top_comp) = fp.component_stack.first() {
        trigger_paths.push(top_comp.clone());
    }

    let lesson = add_lesson(
        usage_dir,
        AddLessonInput {
            id: None,
            scope: Some(LessonScope::Project),
            project_id: Some(pid.clone()),
            category: Some(category),
            trigger_paths,
            symptom,
            rule,
            source_agent: Some(existing.source_agent.clone()),
            source_session: existing.session_ref.clone(),
        },
    )?;

    let mut updated_finding = fp;
    updated_finding.promoted_lesson_id = Some(lesson.id.clone());

    let updated_item = upsert_workspace_item(
        usage_dir,
        UpsertWorkspaceInput {
            id: Some(existing.id),
            project_id: pid,
            project_name: existing.project_name,
            worktree_id: existing.worktree_id,
            target_page: Some(existing.target_page),
            slot: Some(existing.slot),
            kind: Some(existing.kind),
            title: existing.title,
            summary: existing.summary,
            status: Some(existing.status),
            priority: Some(existing.priority),
            source_agent: existing.source_agent,
            session_ref: existing.session_ref,
            tags: existing.tags,
            pinned: Some(existing.pinned),
            order: Some(existing.order),
            finding: Some(updated_finding),
            plan: existing.plan,
            decision: existing.decision,
            consensus: existing.consensus,
            todo: existing.todo,
            blocks: existing.blocks,
        },
    )?;

    Ok((updated_item, lesson))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lessons::load_lessons;
    use crate::workspace_bus::mesh_data_revision_stamp;
    use tempfile::tempdir;

    #[test]
    fn preview_url_validator_accepts_only_loopback_http_urls() {
        assert!(validate_local_preview_url("http://127.0.0.1:5173/app").is_ok());
        assert!(validate_local_preview_url("http://127.0.0.1:5173?tab=1#top").is_ok());
        assert!(validate_local_preview_url("http://localhost:3000").is_ok());
        assert!(validate_local_preview_url("https://localhost:8443/dashboard").is_ok());
        assert!(validate_local_preview_url("http://[::1]:4173/").is_ok());

        assert!(validate_local_preview_url("https://example.com").is_err());
        assert!(validate_local_preview_url("file:///C:/Windows/win.ini").is_err());
        assert!(validate_local_preview_url("javascript:alert(1)").is_err());
        assert!(validate_local_preview_url("http://user:pass@127.0.0.1:3000").is_err());
        assert!(validate_local_preview_url("http://127.0.0.1.evil.com:3000").is_err());
        assert!(validate_local_preview_url("http://localhost:0").is_err());
        assert!(validate_local_preview_url("http://localhost:99999").is_err());
        assert!(validate_local_preview_url("http://localhost:abc").is_err());
        assert!(validate_local_preview_url("http://127.0.0.1:").is_err());
    }

    #[test]
    fn viewport_preset_serializes_with_underscores_and_clears_urls_on_empty_string() {
        assert_eq!(
            serde_json::to_string(&CompareViewportPreset::Desktop1440).unwrap(),
            "\"desktop_1440\""
        );
        assert_eq!(
            serde_json::to_string(&CompareViewportPreset::Laptop1280).unwrap(),
            "\"laptop_1280\""
        );
        assert_eq!(
            serde_json::to_string(&CompareViewportPreset::Mobile390).unwrap(),
            "\"mobile_390\""
        );
        assert_eq!(
            serde_json::from_str::<CompareViewportPreset>("\"desktop1440\"").unwrap(),
            CompareViewportPreset::Desktop1440
        );

        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        std::fs::create_dir_all(&usage).unwrap();

        let s1 = upsert_compare_session(
            &usage,
            UpsertCompareSessionInput {
                project_id: "proj-clear".to_owned(),
                before_url: Some("http://127.0.0.1:4173".to_owned()),
                after_url: Some("http://127.0.0.1:5173".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(s1.before_url.is_some());

        // Passing Some("") explicitly clears saved URLs back to built-in sandbox
        let s2 = upsert_compare_session(
            &usage,
            UpsertCompareSessionInput {
                id: Some(s1.id.clone()),
                project_id: "proj-clear".to_owned(),
                before_url: Some(String::new()),
                after_url: Some(String::new()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(s2.before_url.is_none());
        assert!(s2.after_url.is_none());
    }

    #[test]
    fn compare_session_annotation_and_promote_to_lesson_roundtrip() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        std::fs::create_dir_all(&usage).unwrap();

        let rev0 = mesh_data_revision_stamp(&usage);
        let sess = upsert_compare_session(
            &usage,
            UpsertCompareSessionInput {
                project_id: "proj-helm".to_owned(),
                title: Some("顶栏改版对比".to_owned()),
                before_url: Some("http://127.0.0.1:4173".to_owned()),
                after_url: Some("http://127.0.0.1:5173".to_owned()),
                playback_rate: Some(0.25),
                sync_scroll: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(sess.playback_rate, 0.25);
        assert_eq!(load_compare_sessions(&usage, Some("proj-helm")).len(), 1);
        assert_ne!(mesh_data_revision_stamp(&usage), rev0);

        let ann = submit_visual_annotation(
            &usage,
            VisualAnnotationInput {
                project_id: "proj-helm".to_owned(),
                session_id: Some(sess.id.clone()),
                side: Some("after".to_owned()),
                note: "按钮悬停时出现 2px 高度抖动".to_owned(),
                expected: Some("保持固定高度并仅用 opacity 与背景色微调".to_owned()),
                selector: Some("button[data-action=\"save\"]".to_owned()),
                component_stack: vec!["AgentBoard".to_owned(), "HeaderActions".to_owned()],
                viewport: Some("1280×800 · dark".to_owned()),
                animation_timestamp_ms: Some(140),
                playback_rate: Some(0.25),
                record_lesson: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(ann.lesson.is_none());
        assert!(ann.agent_prompt.contains("140ms"));
        assert!(ann.agent_prompt.contains("AgentBoard > HeaderActions"));
        assert_eq!(
            ann.finding.finding.as_ref().and_then(|f| f.animation_timestamp_ms),
            Some(140)
        );

        let (promoted_item, lesson) = promote_finding_to_lesson(
            &usage,
            "proj-helm",
            &ann.finding.id,
            None,
            None,
        )
        .unwrap();
        assert_eq!(lesson.category, LessonCategory::Motion);
        assert_eq!(
            promoted_item
                .finding
                .as_ref()
                .and_then(|f| f.promoted_lesson_id.as_deref()),
            Some(lesson.id.as_str())
        );
        assert_eq!(load_lessons(&usage, Some("proj-helm"), None).len(), 1);

        assert!(delete_compare_session(&usage, &sess.id).unwrap());
        assert!(load_compare_sessions(&usage, Some("proj-helm")).is_empty());
    }
}
