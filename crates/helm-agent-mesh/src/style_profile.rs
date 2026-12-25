//! Controlled UI Style Profile & Agent Style Proposals.
//!
//! By default Helm renders every native and custom Agent surface with its built-in
//! native UI style & Kit tokens (`mode: "native"`). Users — or Agents proposing an
//! agreed visual direction — can switch to a validated custom Style Profile and reset
//! back to Helm native in one click. No raw CSS injection is ever permitted.

use crate::models::now_iso;
use crate::review_loop::record_activity;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_PROPOSALS: usize = 24;
const MAX_PROJECT_PROFILES: usize = 128;

static STYLE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StyleMode {
    #[default]
    Native,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StyleDensity {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StyleRadius {
    #[default]
    Native,
    Crisp,
    Soft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StyleSurface {
    #[default]
    Native,
    Hairline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CustomBlockPresentation {
    #[default]
    NativeHairline,
    NativeCard,
    MinimalInline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleProfile {
    #[serde(default)]
    pub mode: StyleMode,
    /// Whitelisted preset ("native" | "graphite" | "cobalt" | "emerald" | "amber" | "violet")
    /// or a validated 6-digit hex color like "#2563eb".
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default)]
    pub density: StyleDensity,
    #[serde(default)]
    pub radius: StyleRadius,
    #[serde(default)]
    pub surface_style: StyleSurface,
    #[serde(default)]
    pub custom_block_style: CustomBlockPresentation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

fn default_accent() -> String {
    "native".to_owned()
}

impl Default for StyleProfile {
    fn default() -> Self {
        Self {
            mode: StyleMode::Native,
            accent: default_accent(),
            density: StyleDensity::Comfortable,
            radius: StyleRadius::Native,
            surface_style: StyleSurface::Native,
            custom_block_style: CustomBlockPresentation::NativeHairline,
            label: Some("Helm 原生".to_owned()),
            updated_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StyleProposalStatus {
    #[default]
    Pending,
    Applied,
    Dismissed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleProposal {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    pub source_agent: String,
    pub profile: StyleProfile,
    #[serde(default)]
    pub status: StyleProposalStatus,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleConfigState {
    #[serde(default)]
    pub global: StyleProfile,
    #[serde(default)]
    pub projects: HashMap<String, StyleProfile>,
    #[serde(default)]
    pub proposals: Vec<StyleProposal>,
}

pub fn sanitize_accent(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "native" | "graphite" | "cobalt" | "emerald" | "amber" | "violet"
    ) {
        return lower;
    }
    if trimmed.len() == 7
        && trimmed.starts_with('#')
        && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return trimmed.to_ascii_lowercase();
    }
    "native".to_owned()
}

pub fn sanitize_style_profile(mut profile: StyleProfile) -> StyleProfile {
    profile.accent = sanitize_accent(&profile.accent);
    let is_default_look = profile.accent == "native"
        && profile.density == StyleDensity::Comfortable
        && profile.radius == StyleRadius::Native
        && profile.surface_style == StyleSurface::Native
        && profile.custom_block_style == CustomBlockPresentation::NativeHairline;
    if is_default_look {
        profile.mode = StyleMode::Native;
        if profile.label.is_none() {
            profile.label = Some("Helm 原生".to_owned());
        }
    } else if profile.mode == StyleMode::Native {
        profile.mode = StyleMode::Custom;
    }
    if let Some(ref mut lbl) = profile.label {
        let t = lbl.trim();
        if t.is_empty() {
            profile.label = None;
        } else if t.len() > 64 {
            let mut end = 64;
            while end > 0 && !t.is_char_boundary(end) {
                end -= 1;
            }
            *lbl = t[..end].to_owned();
        } else {
            *lbl = t.to_owned();
        }
    }
    profile.updated_at = Some(now_iso());
    profile
}

fn style_config_path(data_root: &Path) -> PathBuf {
    data_root.join("mesh").join("style-profile.json")
}

pub fn load_style_config(data_root: &Path) -> StyleConfigState {
    let path = style_config_path(data_root);
    let Ok(raw) = fs::read_to_string(path) else {
        return StyleConfigState::default();
    };
    serde_json::from_str::<StyleConfigState>(&raw).unwrap_or_default()
}

fn save_style_config(data_root: &Path, state: &StyleConfigState) -> Result<(), String> {
    let path = style_config_path(data_root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "STYLE_DIR_CREATE_FAILED".to_owned())?;
    }
    let seq = STYLE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp = path.with_extension(format!("tmp.{pid}.{seq}"));
    let bytes = serde_json::to_vec_pretty(state).map_err(|_| "STYLE_ENCODE_FAILED".to_owned())?;
    fs::write(&tmp, bytes).map_err(|_| "STYLE_WRITE_FAILED".to_owned())?;
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path).map_err(|_| {
            let _ = fs::remove_file(&tmp);
            "STYLE_RENAME_FAILED".to_owned()
        })?;
    }
    Ok(())
}

pub fn effective_style_profile(data_root: &Path, project_id: Option<&str>) -> StyleProfile {
    let state = load_style_config(data_root);
    if let Some(pid) = project_id {
        if let Some(proj) = state.projects.get(pid) {
            return proj.clone();
        }
    }
    state.global
}

pub fn set_style_profile(
    data_root: &Path,
    project_id: Option<&str>,
    profile: StyleProfile,
) -> Result<StyleConfigState, String> {
    let mut state = load_style_config(data_root);
    let clean = sanitize_style_profile(profile);
    if let Some(pid) = project_id {
        if state.projects.len() >= MAX_PROJECT_PROFILES && !state.projects.contains_key(pid) {
            return Err("STYLE_PROJECTS_LIMIT_EXCEEDED".to_owned());
        }
        state.projects.insert(pid.to_owned(), clean);
    } else {
        state.global = clean;
    }
    save_style_config(data_root, &state)?;
    Ok(state)
}

pub fn reset_style_profile(
    data_root: &Path,
    project_id: Option<&str>,
) -> Result<StyleConfigState, String> {
    let mut state = load_style_config(data_root);
    if let Some(pid) = project_id {
        state.projects.remove(pid);
    } else {
        state.global = StyleProfile::default();
    }
    save_style_config(data_root, &state)?;
    Ok(state)
}

pub fn propose_style_profile(
    data_root: &Path,
    project_id: Option<&str>,
    title: &str,
    rationale: Option<&str>,
    source_agent: &str,
    profile: StyleProfile,
) -> Result<StyleProposal, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("STYLE_PROPOSAL_TITLE_REQUIRED".to_owned());
    }
    let title_clamped = if title.len() > 80 {
        let mut e = 80;
        while e > 0 && !title.is_char_boundary(e) { e -= 1; }
        title[..e].to_owned()
    } else {
        title.to_owned()
    };
    let rationale_clamped = rationale
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
        .map(|r| {
            if r.len() > 500 {
                let mut e = 500;
                while e > 0 && !r.is_char_boundary(e) { e -= 1; }
                r[..e].to_owned()
            } else {
                r.to_owned()
            }
        });
    let mut state = load_style_config(data_root);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h = DefaultHasher::new();
    title_clamped.hash(&mut h);
    nanos.hash(&mut h);
    let id = format!("sty-{:08x}", (h.finish() & 0xffff_ffff) as u32);
    let proposal = StyleProposal {
        id: id.clone(),
        project_id: project_id.map(str::to_owned),
        title: title_clamped,
        rationale: rationale_clamped,
        source_agent: if source_agent.trim().is_empty() {
            "agent".to_owned()
        } else {
            source_agent.to_owned()
        },
        profile: sanitize_style_profile(profile),
        status: StyleProposalStatus::Pending,
        created_at: now_iso(),
    };
    state.proposals.insert(0, proposal.clone());
    state.proposals.truncate(MAX_PROPOSALS);
    save_style_config(data_root, &state)?;
    record_activity(
        data_root,
        "mcp",
        &proposal.source_agent,
        "style_propose",
        &format!("提出界面风格建议「{}」", proposal.title),
        project_id,
        Some(&proposal.id),
        Some("neutral"),
    );
    Ok(proposal)
}

pub fn resolve_style_proposal(
    data_root: &Path,
    proposal_id: &str,
    apply: bool,
    target_project_id: Option<&str>,
) -> Result<StyleConfigState, String> {
    let mut state = load_style_config(data_root);
    let mut chosen: Option<(Option<String>, StyleProfile)> = None;
    for p in &mut state.proposals {
        if p.id == proposal_id {
            p.status = if apply {
                StyleProposalStatus::Applied
            } else {
                StyleProposalStatus::Dismissed
            };
            chosen = Some((p.project_id.clone(), p.profile.clone()));
            break;
        }
    }
    let Some((prop_pid, profile)) = chosen else {
        return Err("STYLE_PROPOSAL_NOT_FOUND".to_owned());
    };
    if apply {
        if let Some(pid) = target_project_id {
            if state.projects.len() >= MAX_PROJECT_PROFILES && !state.projects.contains_key(pid) {
                return Err("STYLE_PROJECTS_LIMIT_EXCEEDED".to_owned());
            }
            state.projects.insert(pid.to_owned(), sanitize_style_profile(profile));
        } else {
            let _ = prop_pid;
            state.global = sanitize_style_profile(profile);
        }
    }
    save_style_config(data_root, &state)?;
    Ok(state)
}

pub const NATIVE_STYLE_TOKENS_MD: &str = r##"# Helm Native UI Style & Kit Token Reference

- **Design philosophy**: High clarity, frameless hairline lists, zero card-in-card clutter, zero decorative filler text, human language only.
- **Typography scale**: `text-display` / `text-title` / `text-subtitle` / `text-body` / `text-caption` / `text-micro`, numeric figures use `tabular-nums`.
- **Radii**: Controls `8px` (`rounded-lg`), Popovers `12px` (`rounded-xl`), Cards `16px` (`rounded-2xl`), Pills `9999px`.
- **Motion**: Critical damping (`bounce: 0`) for standard UI states (0.18s micro / 0.30s state / 0.38s layout); only gesture-driven sheets allow subtle bounce.
- **Customizable StyleProfile fields**:
  - `accent`: `"native" | "graphite" | "cobalt" | "emerald" | "amber" | "violet" | "#rrggbb"`
  - `density`: `"comfortable" | "compact"`
  - `radius`: `"native" | "crisp" | "soft"`
  - `surfaceStyle`: `"native" | "hairline"`
  - `customBlockStyle`: `"native_hairline" | "native_card" | "minimal_inline"`
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn style_profile_sanitizes_accent_and_applies_proposals() {
        let dir = tempdir().unwrap();
        assert_eq!(sanitize_accent("javascript:alert(1)"), "native");
        assert_eq!(sanitize_accent("#2563EB"), "#2563eb");
        assert_eq!(sanitize_accent("cobalt"), "cobalt");

        let prop = propose_style_profile(
            dir.path(),
            Some("proj-1"),
            "紧凑冷静蓝",
            Some("提升表格信息密度"),
            "claude",
            StyleProfile {
                mode: StyleMode::Custom,
                accent: "cobalt".to_owned(),
                density: StyleDensity::Compact,
                radius: StyleRadius::Crisp,
                surface_style: StyleSurface::Hairline,
                custom_block_style: CustomBlockPresentation::NativeHairline,
                label: Some("紧凑冷静蓝".to_owned()),
                updated_at: None,
            },
        )
        .unwrap();
        assert_eq!(prop.status, StyleProposalStatus::Pending);

        let applied = resolve_style_proposal(dir.path(), &prop.id, true, Some("proj-1")).unwrap();
        assert_eq!(applied.projects["proj-1"].accent, "cobalt");
        assert_eq!(applied.projects["proj-1"].density, StyleDensity::Compact);

        let reset = reset_style_profile(dir.path(), Some("proj-1")).unwrap();
        assert!(!reset.projects.contains_key("proj-1"));
        assert_eq!(effective_style_profile(dir.path(), Some("proj-1")).mode, StyleMode::Native);
    }
}
