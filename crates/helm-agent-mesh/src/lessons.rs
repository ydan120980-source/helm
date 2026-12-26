//! Project & global Lessons / Pitfalls memory (`<usage_dir>/mesh/lessons.json`).
//!
//! Captures concrete project pitfalls (`symptom`) and actionable prevention rules (`rule`)
//! with optional `trigger_paths` matching so Helm automatically injects the most relevant
//! lessons into `helm_get_project_context`, `HandoffBundle`, and Custom Views.

use crate::models::now_iso;
use crate::store_io::{
    clamp_str, read_json_bounded, sanitize_safe_key, validate_safe_segment, with_file_lock,
    write_json_atomic, MAX_MESH_JSON_BYTES,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_LESSONS: usize = 300;
const MAX_TRIGGER_PATHS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LessonScope {
    #[default]
    Project,
    Global,
}

impl LessonScope {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "global" | "all" => Self::Global,
            _ => Self::Project,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LessonCategory {
    Ui,
    Motion,
    Backend,
    Context,
    #[default]
    Workflow,
}

impl LessonCategory {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ui" | "visual" | "css" | "layout" => Self::Ui,
            "motion" | "animation" | "spring" => Self::Motion,
            "backend" | "rust" | "api" | "db" | "perf" => Self::Backend,
            "context" | "cache" | "handoff" | "token" => Self::Context,
            _ => Self::Workflow,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ui => "ui",
            Self::Motion => "motion",
            Self::Backend => "backend",
            Self::Context => "context",
            Self::Workflow => "workflow",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Ui => "界面视觉",
            Self::Motion => "动效交互",
            Self::Backend => "后端引擎",
            Self::Context => "上下文与缓存",
            Self::Workflow => "研发流程",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LessonEntry {
    pub id: String,
    #[serde(default)]
    pub scope: LessonScope,
    #[serde(default, alias = "project_id", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default)]
    pub category: LessonCategory,
    #[serde(default, alias = "trigger_paths")]
    pub trigger_paths: Vec<String>,
    pub symptom: String,
    pub rule: String,
    #[serde(default, alias = "source_agent", skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    #[serde(default, alias = "source_session", skip_serializing_if = "Option::is_none")]
    pub source_session: Option<String>,
    #[serde(default, alias = "hit_count")]
    pub hit_count: u32,
    #[serde(default, alias = "created_at")]
    pub created_at: String,
    #[serde(default, alias = "updated_at")]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddLessonInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub scope: Option<LessonScope>,
    #[serde(default, alias = "project_id")]
    pub project_id: Option<String>,
    #[serde(default)]
    pub category: Option<LessonCategory>,
    #[serde(default, alias = "trigger_paths")]
    pub trigger_paths: Vec<String>,
    pub symptom: String,
    pub rule: String,
    #[serde(default, alias = "source_agent")]
    pub source_agent: Option<String>,
    #[serde(default, alias = "source_session")]
    pub source_session: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LessonsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    lessons: Vec<LessonEntry>,
}

pub fn lessons_path(usage_dir: &Path) -> PathBuf {
    usage_dir.join("mesh").join("lessons.json")
}

fn load_file_locked(usage_dir: &Path) -> LessonsFile {
    read_json_bounded(&lessons_path(usage_dir), MAX_MESH_JSON_BYTES, true)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn save_file_locked(usage_dir: &Path, mut file: LessonsFile) -> Result<(), String> {
    file.version = 1;
    file.lessons.sort_by(|a, b| {
        b.hit_count
            .cmp(&a.hit_count)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    if file.lessons.len() > MAX_LESSONS {
        file.lessons.truncate(MAX_LESSONS);
    }
    write_json_atomic(&lessons_path(usage_dir), &file)
}

fn sanitize_trigger_paths(raw: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw.into_iter().take(MAX_TRIGGER_PATHS) {
        let norm = item
            .trim()
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_owned();
        let clean = clamp_str(norm, 120);
        if !clean.is_empty() && !out.iter().any(|e: &String| e.eq_ignore_ascii_case(&clean)) {
            out.push(clean);
        }
    }
    out
}

fn next_lesson_id(category: LessonCategory, symptom: &str, existing: &[LessonEntry]) -> String {
    let base = sanitize_safe_key(symptom);
    let prefix = format!("les-{}-{}", category.as_str(), base);
    let candidate = clamp_str(prefix, 56).trim_end_matches('…').to_owned();
    if !existing.iter().any(|l| l.id == candidate) {
        return candidate;
    }
    for seq in 2..=999 {
        let next = format!("{candidate}-{seq}");
        if !existing.iter().any(|l| l.id == next) {
            return next;
        }
    }
    format!("les-{}", chrono::Utc::now().timestamp_millis())
}

pub fn load_lessons(
    usage_dir: &Path,
    project_id: Option<&str>,
    category: Option<LessonCategory>,
) -> Vec<LessonEntry> {
    let mut list = load_file_locked(usage_dir).lessons;
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        list.retain(|l| l.scope == LessonScope::Global || l.project_id.as_deref() == Some(pid));
    }
    if let Some(cat) = category {
        list.retain(|l| l.category == cat);
    }
    list
}

pub fn add_lesson(usage_dir: &Path, input: AddLessonInput) -> Result<LessonEntry, String> {
    let symptom = clamp_str(input.symptom.trim().to_owned(), 360);
    let rule = clamp_str(input.rule.trim().to_owned(), 600);
    if symptom.is_empty() {
        return Err("LESSON_SYMPTOM_REQUIRED".to_owned());
    }
    if rule.is_empty() {
        return Err("LESSON_RULE_REQUIRED".to_owned());
    }

    let path = lessons_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let now = now_iso();
        let category = input.category.unwrap_or_default();
        let resolved_id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => validate_safe_segment(raw, true)
                .unwrap_or_else(|_| sanitize_safe_key(raw)),
            None => next_lesson_id(category, &symptom, &file.lessons),
        };
        let existing_idx = file.lessons.iter().position(|l| l.id == resolved_id);
        let existing = existing_idx.map(|idx| file.lessons[idx].clone());

        let requested_scope = input
            .scope
            .or_else(|| existing.as_ref().map(|e| e.scope))
            .unwrap_or_else(|| {
                if input.project_id.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                    LessonScope::Project
                } else {
                    LessonScope::Global
                }
            });
        let project_id = if requested_scope == LessonScope::Global {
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
        // Never persist an invisible orphan (`scope=project` with `project_id=None`).
        let scope = if project_id.is_none() {
            LessonScope::Global
        } else {
            requested_scope
        };

        let entry = LessonEntry {
            id: resolved_id,
            scope,
            project_id,
            category,
            trigger_paths: sanitize_trigger_paths(input.trigger_paths),
            symptom,
            rule,
            source_agent: input
                .source_agent
                .map(|s| clamp_str(s.trim().to_owned(), 48))
                .filter(|s| !s.is_empty())
                .or_else(|| existing.as_ref().and_then(|e| e.source_agent.clone())),
            source_session: input
                .source_session
                .map(|s| clamp_str(s.trim().to_owned(), 120))
                .filter(|s| !s.is_empty())
                .or_else(|| existing.as_ref().and_then(|e| e.source_session.clone())),
            hit_count: existing.as_ref().map(|e| e.hit_count).unwrap_or(0),
            created_at: existing
                .as_ref()
                .map(|e| e.created_at.clone())
                .unwrap_or_else(|| now.clone()),
            updated_at: now,
        };

        if let Some(idx) = existing_idx {
            file.lessons[idx] = entry.clone();
        } else {
            if file.lessons.len() >= MAX_LESSONS {
                file.lessons.pop();
            }
            file.lessons.push(entry.clone());
        }
        save_file_locked(usage_dir, file)?;
        Ok(entry)
    })
}

pub fn delete_lesson(usage_dir: &Path, id: &str) -> Result<bool, String> {
    let target = id.trim();
    if target.is_empty() {
        return Err("LESSON_ID_REQUIRED".to_owned());
    }
    let path = lessons_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let before = file.lessons.len();
        file.lessons.retain(|l| l.id != target);
        let removed = file.lessons.len() != before;
        if removed {
            save_file_locked(usage_dir, file)?;
        }
        Ok(removed)
    })
}

pub fn record_lesson_hit(usage_dir: &Path, id: &str) -> Result<LessonEntry, String> {
    let target = id.trim();
    let path = lessons_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let Some(entry) = file.lessons.iter_mut().find(|l| l.id == target) else {
            return Err(format!("LESSON_NOT_FOUND:{target}"));
        };
        entry.hit_count = entry.hit_count.saturating_add(1);
        entry.updated_at = now_iso();
        let out = entry.clone();
        save_file_locked(usage_dir, file)?;
        Ok(out)
    })
}

fn path_match_score(lesson: &LessonEntry, dirty_norm: &[String]) -> usize {
    if lesson.trigger_paths.is_empty() || dirty_norm.is_empty() {
        return 0;
    }
    let mut hits = 0usize;
    for trigger in &lesson.trigger_paths {
        let t = trigger.to_ascii_lowercase();
        if dirty_norm
            .iter()
            .any(|p| p.starts_with(&t) || p.contains(&t))
        {
            hits += 1;
        }
    }
    hits
}

/// Selects the highest-signal active lessons for a project, prioritizing lessons whose
/// `trigger_paths` match currently modified worktree paths, then project-scoped lessons,
/// then global rules. Bounded to `limit` (typically 8) to keep prompts compact.
pub fn match_lessons_for_project(
    usage_dir: &Path,
    project_id: Option<&str>,
    dirty_paths: &[String],
    limit: usize,
) -> Vec<LessonEntry> {
    let candidates = load_lessons(usage_dir, project_id, None);
    let dirty_norm: Vec<String> = dirty_paths
        .iter()
        .map(|p| p.trim().replace('\\', "/").trim_start_matches("./").to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .collect();

    let mut scored: Vec<(usize, bool, LessonEntry)> = candidates
        .into_iter()
        .map(|l| {
            let score = path_match_score(&l, &dirty_norm);
            let is_project = l.scope == LessonScope::Project
                && project_id.is_some_and(|pid| l.project_id.as_deref() == Some(pid));
            (score, is_project, l)
        })
        .collect();

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.hit_count.cmp(&a.2.hit_count))
            .then_with(|| b.2.updated_at.cmp(&a.2.updated_at))
    });

    scored
        .into_iter()
        .take(limit.clamp(1, 20))
        .map(|(_, _, l)| l)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace_bus::mesh_data_revision_stamp;
    use tempfile::tempdir;

    #[test]
    fn lessons_crud_path_matching_and_revision_bump() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        std::fs::create_dir_all(&usage).unwrap();

        let rev0 = mesh_data_revision_stamp(&usage);
        let l_ui = add_lesson(
            &usage,
            AddLessonInput {
                scope: Some(LessonScope::Project),
                project_id: Some("proj-helm".to_owned()),
                category: Some(LessonCategory::Ui),
                trigger_paths: vec!["ui/src/kit/".to_owned(), "ui/src/theme/".to_owned()],
                symptom: "kit 内散写 transition 字面量会被设计守卫拦截".to_owned(),
                rule: "所有弹簧参数必须定义在 ui/src/design/motion.ts 中再引用".to_owned(),
                source_agent: Some("claude".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        let _l_global = add_lesson(
            &usage,
            AddLessonInput {
                scope: Some(LessonScope::Global),
                category: Some(LessonCategory::Workflow),
                trigger_paths: vec![],
                symptom: "PowerShell 5.1 重定向 git diff 产出 UTF-16LE 补丁损坏".to_owned(),
                rule: "始终使用 git diff --binary --output=<path> 导出补丁".to_owned(),
                ..Default::default()
            },
        )
        .unwrap();
        let _l_other = add_lesson(
            &usage,
            AddLessonInput {
                scope: Some(LessonScope::Project),
                project_id: Some("proj-other".to_owned()),
                category: Some(LessonCategory::Backend),
                symptom: "其他项目规则".to_owned(),
                rule: "不应泄漏到 proj-helm".to_owned(),
                ..Default::default()
            },
        )
        .unwrap();

        assert_ne!(mesh_data_revision_stamp(&usage), rev0);

        let matched = match_lessons_for_project(
            &usage,
            Some("proj-helm"),
            &["ui/src/kit/charts/bar-chart.tsx".to_owned()],
            8,
        );
        assert_eq!(matched.len(), 2);
        assert_eq!(matched[0].id, l_ui.id);

        let bumped = record_lesson_hit(&usage, &l_ui.id).unwrap();
        assert_eq!(bumped.hit_count, 1);

        assert!(delete_lesson(&usage, &l_ui.id).unwrap());
        assert_eq!(load_lessons(&usage, Some("proj-helm"), None).len(), 1);

        // Orphan guard: scope=Project with no project_id normalizes to Global.
        let orphan = add_lesson(
            &usage,
            AddLessonInput {
                scope: Some(LessonScope::Project),
                project_id: None,
                category: Some(LessonCategory::Workflow),
                symptom: "无项目上下文误选仅当前项目".to_owned(),
                rule: "缺省 project_id 时自动回落全局避免孤儿记录".to_owned(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(orphan.scope, LessonScope::Global);
        assert!(orphan.project_id.is_none());
    }
}
