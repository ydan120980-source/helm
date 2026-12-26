//! Unified hot-driven Health Signal Engine (`mesh/health_signals.json`).
//!
//! Aggregates runtime faults (frontend uncaught errors, collector failures, MCP drift),
//! quota warnings, cost/token spikes, governance defects/pending rules, and storage bloat
//! into a deduplicated, cross-process locked inbox with monotonic revision numbers.
//!
//! Feeds 3 hot delivery paths to connected Agents:
//! 1. MCP `resources/subscribe` -> `notifications/resources/updated` (`helm://signals/inbox`)
//! 2. Runtime Hook 1-2 line quiet alert banner (`runtime_hook.rs`)
//! 3. Top-level `hotAlerts` piggyback on `helm_get_project_context` / `helm_list_projects`

use crate::models::now_iso;
use crate::store_io::{
    clamp_str, read_json_bounded, with_file_lock, write_json_atomic, MAX_MESH_JSON_BYTES,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MAX_SIGNALS: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalCategory {
    AppFault,
    QuotaAlert,
    CostSpike,
    GovernanceAlert,
    StorageAlert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignalSeverity {
    P0,
    P1,
    P2,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthSignal {
    pub id: String,
    pub dedupe_key: String,
    pub category: SignalCategory,
    pub severity: SignalSeverity,
    pub title: String,
    pub summary: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_action: Option<String>,
    #[serde(default)]
    pub acked: bool,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default = "default_one")]
    pub occurrence_count: u32,
    pub first_seen_at: String,
    pub last_seen_at: String,
}

fn default_one() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthSignalInput {
    pub dedupe_key: String,
    pub category: SignalCategory,
    pub severity: SignalSeverity,
    pub title: String,
    pub summary: String,
    pub source: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub suggested_action: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthSignalStore {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub signals: Vec<HealthSignal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotAlertsSummary {
    pub revision: u64,
    pub unread_count: usize,
    pub active_count: usize,
    pub alerts: Vec<HealthSignal>,
}

pub fn health_signals_path(data_root: &Path) -> PathBuf {
    data_root.join("mesh").join("health_signals.json")
}

fn signal_id_for_key(dedupe_key: &str) -> String {
    let mut h = Sha256::new();
    h.update(dedupe_key.as_bytes());
    format!("sig-{}", &format!("{:x}", h.finalize())[..10])
}

fn sort_signals(signals: &mut Vec<HealthSignal>) {
    signals.sort_by(|a, b| {
        a.resolved
            .cmp(&b.resolved)
            .then_with(|| a.acked.cmp(&b.acked))
            .then_with(|| a.severity.cmp(&b.severity))
            .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
    });
    if signals.len() > MAX_SIGNALS {
        signals.truncate(MAX_SIGNALS);
    }
}

pub fn load_health_signals_store(data_root: &Path) -> HealthSignalStore {
    let path = health_signals_path(data_root);
    read_json_bounded::<HealthSignalStore>(&path, MAX_MESH_JSON_BYTES, false)
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Records or deduplicates a single hot health signal (e.g., frontend uncaught error or runtime fault).
pub fn record_health_signal(
    data_root: &Path,
    input: HealthSignalInput,
) -> Result<(HealthSignal, u64), String> {
    let dedupe_key = clamp_str(input.dedupe_key.trim().to_owned(), 160);
    if dedupe_key.is_empty() {
        return Err("SIGNAL_DEDUPE_KEY_EMPTY".to_owned());
    }
    let title = clamp_str(input.title.trim().to_owned(), 180);
    if title.is_empty() {
        return Err("SIGNAL_TITLE_EMPTY".to_owned());
    }
    let summary = clamp_str(input.summary.trim().to_owned(), 600);
    let source = clamp_str(input.source.trim().to_owned(), 80);
    let suggested = input
        .suggested_action
        .map(|s| clamp_str(s.trim().to_owned(), 240))
        .filter(|s| !s.is_empty());
    let now = now_iso();
    let path = health_signals_path(data_root);

    with_file_lock(&path, || {
        let mut store: HealthSignalStore =
            read_json_bounded(&path, MAX_MESH_JSON_BYTES, true)?.unwrap_or_default();

        let signal = if let Some(existing) = store.signals.iter_mut().find(|s| s.dedupe_key == dedupe_key) {
            let was_closed = existing.resolved;
            let escalated = input.severity < existing.severity;
            existing.category = input.category;
            existing.severity = input.severity;
            existing.title = title.clone();
            existing.summary = summary.clone();
            existing.source = source.clone();
            existing.project_id = input.project_id.clone();
            existing.suggested_action = suggested.clone();
            existing.occurrence_count = existing.occurrence_count.saturating_add(1);
            existing.last_seen_at = now.clone();
            if was_closed || escalated {
                existing.resolved = false;
                existing.acked = false;
                store.revision = store.revision.saturating_add(1);
            }
            existing.clone()
        } else {
            let created = HealthSignal {
                id: signal_id_for_key(&dedupe_key),
                dedupe_key: dedupe_key.clone(),
                category: input.category,
                severity: input.severity,
                title,
                summary,
                source,
                project_id: input.project_id,
                suggested_action: suggested,
                acked: false,
                resolved: false,
                occurrence_count: 1,
                first_seen_at: now.clone(),
                last_seen_at: now.clone(),
            };
            store.signals.insert(0, created.clone());
            store.revision = store.revision.saturating_add(1);
            created
        };

        sort_signals(&mut store.signals);
        store.updated_at = now;
        write_json_atomic(&path, &store)?;
        Ok((signal, store.revision))
    })
}

/// Synchronizes a set of observed signals owned by `source_prefix` (e.g. `"quota:"` or `"collector:"`):
/// opens new ones, updates summaries, and auto-resolves ones that disappeared.
/// Writes disk & bumps `revision` ONLY when semantic state actually changes.
pub fn sync_observed_signals(
    data_root: &Path,
    source_prefix: &str,
    observed: Vec<HealthSignalInput>,
) -> Result<u64, String> {
    let path = health_signals_path(data_root);
    let now = now_iso();
    with_file_lock(&path, || {
        let mut store: HealthSignalStore =
            read_json_bounded(&path, MAX_MESH_JSON_BYTES, true)?.unwrap_or_default();
        let mut active_keys = HashSet::new();
        let mut mutated = false;

        for item in observed {
            let dk = clamp_str(item.dedupe_key.trim().to_owned(), 160);
            if dk.is_empty() {
                continue;
            }
            active_keys.insert(dk.clone());
            let title = clamp_str(item.title.trim().to_owned(), 180);
            let summary = clamp_str(item.summary.trim().to_owned(), 600);
            let suggested = item
                .suggested_action
                .map(|s| clamp_str(s.trim().to_owned(), 240))
                .filter(|s| !s.is_empty());

            if let Some(existing) = store.signals.iter_mut().find(|s| s.dedupe_key == dk) {
                if existing.resolved || existing.severity != item.severity || existing.title != title || existing.summary != summary {
                    let reopened = existing.resolved;
                    existing.title = title;
                    existing.summary = summary;
                    existing.severity = item.severity;
                    existing.suggested_action = suggested;
                    existing.last_seen_at = now.clone();
                    if reopened {
                        existing.resolved = false;
                        existing.acked = false;
                        existing.occurrence_count = existing.occurrence_count.saturating_add(1);
                    }
                    mutated = true;
                }
            } else {
                store.signals.insert(
                    0,
                    HealthSignal {
                        id: signal_id_for_key(&dk),
                        dedupe_key: dk,
                        category: item.category,
                        severity: item.severity,
                        title,
                        summary,
                        source: clamp_str(item.source, 80),
                        project_id: item.project_id,
                        suggested_action: suggested,
                        acked: false,
                        resolved: false,
                        occurrence_count: 1,
                        first_seen_at: now.clone(),
                        last_seen_at: now.clone(),
                    },
                );
                mutated = true;
            }
        }

        for sig in &mut store.signals {
            if !sig.resolved
                && sig.dedupe_key.starts_with(source_prefix)
                && !active_keys.contains(&sig.dedupe_key)
            {
                sig.resolved = true;
                sig.last_seen_at = now.clone();
                mutated = true;
            }
        }

        if mutated {
            sort_signals(&mut store.signals);
            store.revision = store.revision.saturating_add(1);
            store.updated_at = now;
            write_json_atomic(&path, &store)?;
        }
        Ok(store.revision)
    })
}

pub fn ack_health_signal(
    data_root: &Path,
    signal_id: &str,
    acked: Option<bool>,
    resolved: Option<bool>,
) -> Result<Option<HealthSignal>, String> {
    let path = health_signals_path(data_root);
    let now = now_iso();
    with_file_lock(&path, || {
        let mut store: HealthSignalStore =
            read_json_bounded(&path, MAX_MESH_JSON_BYTES, true)?.unwrap_or_default();
        let mut updated = None;
        for sig in &mut store.signals {
            if sig.id == signal_id || sig.dedupe_key == signal_id {
                if let Some(a) = acked {
                    sig.acked = a;
                }
                if let Some(r) = resolved {
                    sig.resolved = r;
                }
                sig.last_seen_at = now.clone();
                updated = Some(sig.clone());
                break;
            }
        }
        if updated.is_some() {
            sort_signals(&mut store.signals);
            store.revision = store.revision.saturating_add(1);
            store.updated_at = now;
            write_json_atomic(&path, &store)?;
        }
        Ok(updated)
    })
}

pub fn list_health_signals(
    data_root: &Path,
    include_resolved: bool,
    project_id: Option<&str>,
) -> (u64, Vec<HealthSignal>) {
    let store = load_health_signals_store(data_root);
    let list = store
        .signals
        .into_iter()
        .filter(|s| include_resolved || !s.resolved)
        .filter(|s| {
            project_id.is_none()
                || s.project_id.is_none()
                || s.project_id.as_deref() == project_id
        })
        .collect();
    (store.revision, list)
}

pub fn hot_alerts_for_context(
    data_root: &Path,
    project_id: Option<&str>,
    max_items: usize,
) -> HotAlertsSummary {
    let (revision, active) = list_health_signals(data_root, false, project_id);
    let unread_count = active.iter().filter(|s| !s.acked).count();
    let active_count = active.len();
    let alerts = active
        .into_iter()
        .filter(|s| !s.acked || s.severity == SignalSeverity::P0)
        .take(max_items.clamp(1, 10))
        .collect();
    HotAlertsSummary {
        revision,
        unread_count,
        active_count,
        alerts,
    }
}

/// Returns a terse 1-2 line reminder for Agent runtime hooks when unread P0/P1 signals exist.
/// Returns `None` when quiet (zero token noise on healthy runs).
pub fn format_hook_alert_banner(data_root: &Path, project_id: Option<&str>) -> Option<String> {
    let summary = hot_alerts_for_context(data_root, project_id, 2);
    let high: Vec<&HealthSignal> = summary
        .alerts
        .iter()
        .filter(|s| !s.acked && matches!(s.severity, SignalSeverity::P0 | SignalSeverity::P1))
        .collect();
    if high.is_empty() {
        return None;
    }
    let headlines: Vec<String> = high.iter().map(|s| s.title.clone()).collect();
    Some(format!(
        "[Helm 热自检] 发现 {} 项未读预警：{}。建议先提醒用户并调用 helm_signals_list 查看现场（切勿未经确认修改代码或配置）。",
        summary.unread_count,
        headlines.join("；")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "helm-signals-{tag}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn health_signals_dedupe_auto_resolve_and_format_quiet_banner() {
        let dir = tmp_dir("lifecycle");
        assert!(format_hook_alert_banner(&dir, None).is_none());

        let (s1, rev1) = record_health_signal(
            &dir,
            HealthSignalInput {
                dedupe_key: "fault:ui:render-crash".to_owned(),
                category: SignalCategory::AppFault,
                severity: SignalSeverity::P1,
                title: "前端渲染发生未捕获异常".to_owned(),
                summary: "TypeError: Cannot read properties of undefined".to_owned(),
                source: "ui_runtime".to_owned(),
                project_id: None,
                suggested_action: Some("调用 helm_app_health 检查堆栈".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(rev1, 1);
        assert_eq!(s1.occurrence_count, 1);

        // Duplicate occurrence increments count without spamming revision
        let (s2, rev2) = record_health_signal(
            &dir,
            HealthSignalInput {
                dedupe_key: "fault:ui:render-crash".to_owned(),
                category: SignalCategory::AppFault,
                severity: SignalSeverity::P1,
                title: "前端渲染发生未捕获异常".to_owned(),
                summary: "TypeError: Cannot read properties of undefined".to_owned(),
                source: "ui_runtime".to_owned(),
                project_id: None,
                suggested_action: None,
            },
        )
        .unwrap();
        assert_eq!(s2.occurrence_count, 2);
        assert_eq!(rev2, 1);

        let banner = format_hook_alert_banner(&dir, None).expect("banner present");
        assert!(banner.contains("前端渲染发生未捕获异常"));

        // Observed sync auto-resolves vanished quota alerts
        let rev3 = sync_observed_signals(
            &dir,
            "quota:",
            vec![HealthSignalInput {
                dedupe_key: "quota:low:acc-1".to_owned(),
                category: SignalCategory::QuotaAlert,
                severity: SignalSeverity::P1,
                title: "账号 2 额度剩 14%".to_owned(),
                summary: "低于 20% 阈值".to_owned(),
                source: "quota_readonly".to_owned(),
                project_id: None,
                suggested_action: None,
            }],
        )
        .unwrap();
        assert!(rev3 > rev2);
        let rev4 = sync_observed_signals(&dir, "quota:", Vec::new()).unwrap();
        assert!(rev4 > rev3);
        let (_, active) = list_health_signals(&dir, false, None);
        assert!(active.iter().all(|s| !s.dedupe_key.starts_with("quota:")));

        // Ack silences banner
        ack_health_signal(&dir, &s1.id, Some(true), None).unwrap();
        assert!(format_hook_alert_banner(&dir, None).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
