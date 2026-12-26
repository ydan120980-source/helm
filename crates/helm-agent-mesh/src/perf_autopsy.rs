//! Phase 3: Human-Readable Frontend + Backend Performance Autopsy Studio.
//!
//! Tracks real before/after frontend frame/long-task/CLS/rerender hotspots, backend
//! p50/p95/p99 latency + N+1/IO counts, and steady-state memory slope leak detection,
//! synthesizing an honest Anti-Bluff Evidence Card (never zero-filling unmeasured metrics).
//!
//! Strictly acyclic within `helm-agent-mesh` (depends only on `models`, `store_io`,
//! `workspace_bus`, and `lessons`).

use crate::lessons::{add_lesson, AddLessonInput, LessonCategory, LessonEntry, LessonScope};
use crate::models::now_iso;
use crate::store_io::{
    read_json_bounded, sanitize_safe_key, validate_safe_segment, with_file_lock,
    write_json_atomic, MAX_MESH_JSON_BYTES,
};
use crate::workspace_bus::{
    upsert_workspace_item, FindingPayload, SurfacePageId, SurfaceSlot, UpsertWorkspaceInput,
    WorkspaceItem, WorkspaceItemKind, WorkspaceItemStatus, WorkspacePriority,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const PERF_AUTOPSIES_FILE: &str = "perf-autopsies.json";
const MAX_PERF_RUNS: usize = 48;
const MAX_MEMORY_SAMPLES: usize = 120;
const MAX_HOTSPOTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PerfDomain {
    Frontend,
    Backend,
    #[default]
    Fullstack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PerfPhase {
    Before,
    #[default]
    After,
    Baseline,
    Spot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PerfProvenance {
    #[default]
    Measured,
    AgentReported,
    Synthetic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLeakVerdict {
    Stable,
    Watch,
    Leaking,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PerfEvidenceVerdict {
    VerifiedFaster,
    Mixed,
    Regressed,
    #[default]
    InsufficientEvidence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfHotspot {
    pub name: String,
    #[serde(default = "default_hotspot_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "avg_ms")]
    pub avg_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "max_ms")]
    pub max_ms: Option<f64>,
    #[serde(default, alias = "impact_summary")]
    pub impact_summary: String,
}

fn default_hotspot_kind() -> String {
    "long_task".to_owned()
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySamplePoint {
    #[serde(alias = "elapsed_sec")]
    pub elapsed_sec: f64,
    #[serde(alias = "rss_mb")]
    pub rss_mb: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrontendPerfMetrics {
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "avg_fps")]
    pub avg_fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "p5_fps")]
    pub p5_fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "dropped_frames")]
    pub dropped_frames: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "long_task_count")]
    pub long_task_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "max_long_task_ms")]
    pub max_long_task_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "total_blocking_time_ms")]
    pub total_blocking_time_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "cls_score")]
    pub cls_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "inp_ms")]
    pub inp_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "dom_mutations_per_sec")]
    pub dom_mutations_per_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "js_heap_mb")]
    pub js_heap_mb: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "js_heap_delta_mb")]
    pub js_heap_delta_mb: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendPerfMetrics {
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "target_label")]
    pub target_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "sample_count")]
    pub sample_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "p50_ms")]
    pub p50_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "p95_ms")]
    pub p95_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "p99_ms")]
    pub p99_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "max_ms")]
    pub max_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "error_rate_pct")]
    pub error_rate_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "throughput_rps")]
    pub throughput_rps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "payload_bytes")]
    pub payload_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "db_query_count")]
    pub db_query_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "n_plus_one_count")]
    pub n_plus_one_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "io_wait_ms")]
    pub io_wait_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryAutopsySummary {
    pub sample_count: usize,
    pub duration_sec: f64,
    pub start_mb: f64,
    pub end_mb: f64,
    pub peak_mb: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slope_mb_per_hour: Option<f64>,
    pub verdict: MemoryLeakVerdict,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfAutopsyRun {
    pub id: String,
    pub project_id: String,
    pub group_key: String,
    pub title: String,
    #[serde(default)]
    pub domain: PerfDomain,
    #[serde(default)]
    pub phase: PerfPhase,
    #[serde(default)]
    pub provenance: PerfProvenance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    #[serde(default = "default_source_agent")]
    pub source_agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_or_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frontend: Option<FrontendPerfMetrics>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<BackendPerfMetrics>,
    #[serde(default)]
    pub memory_samples: Vec<MemorySamplePoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_summary: Option<MemoryAutopsySummary>,
    #[serde(default)]
    pub hotspots: Vec<PerfHotspot>,
    pub created_at: String,
    pub updated_at: String,
}

fn default_source_agent() -> String {
    "helm-probe".to_owned()
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordPerfAutopsyInput {
    pub id: Option<String>,
    #[serde(alias = "project_id")]
    pub project_id: String,
    #[serde(alias = "group_key")]
    pub group_key: Option<String>,
    pub title: Option<String>,
    pub domain: Option<PerfDomain>,
    pub phase: Option<PerfPhase>,
    pub provenance: Option<PerfProvenance>,
    pub branch: Option<String>,
    #[serde(alias = "commit_sha")]
    pub commit_sha: Option<String>,
    #[serde(alias = "source_agent")]
    pub source_agent: Option<String>,
    #[serde(alias = "url_or_command")]
    pub url_or_command: Option<String>,
    pub notes: Option<String>,
    pub frontend: Option<FrontendPerfMetrics>,
    pub backend: Option<BackendPerfMetrics>,
    #[serde(default, alias = "memory_samples")]
    pub memory_samples: Vec<MemorySamplePoint>,
    #[serde(default)]
    pub hotspots: Vec<PerfHotspot>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfMetricDelta {
    pub id: String,
    pub label: String,
    pub unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta_pct: Option<f64>,
    pub lower_is_better: bool,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AntiBluffFlag {
    pub id: String,
    pub severity: String,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfEvidenceCard {
    pub group_key: String,
    pub project_id: String,
    pub title: String,
    pub domain: PerfDomain,
    pub verdict: PerfEvidenceVerdict,
    pub headline: String,
    pub plain_summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_run_id: Option<String>,
    pub before_provenance: Option<PerfProvenance>,
    pub after_provenance: Option<PerfProvenance>,
    pub deltas: Vec<PerfMetricDelta>,
    pub anti_bluff_flags: Vec<AntiBluffFlag>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_summary: Option<MemoryAutopsySummary>,
    pub top_hotspots: Vec<PerfHotspot>,
    pub agent_fix_prompt: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfDispatchResult {
    pub finding: WorkspaceItem,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lesson: Option<LessonEntry>,
    pub agent_prompt: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PerfAutopsiesFile {
    #[serde(default = "default_schema_ver")]
    version: u32,
    #[serde(default)]
    runs: Vec<PerfAutopsyRun>,
}

fn default_schema_ver() -> u32 {
    1
}

fn clamp_str(s: String, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s;
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn clean_opt_f64_scale(v: Option<f64>, min: f64, max: f64, scale: f64) -> Option<f64> {
    v.filter(|n| n.is_finite())
        .map(|n| (n.clamp(min, max) * scale).round() / scale)
}

fn clean_opt_f64(v: Option<f64>, min: f64, max: f64) -> Option<f64> {
    clean_opt_f64_scale(v, min, max, 100.0)
}

fn sanitize_frontend(f: FrontendPerfMetrics) -> FrontendPerfMetrics {
    FrontendPerfMetrics {
        avg_fps: clean_opt_f64(f.avg_fps, 0.0, 360.0),
        p5_fps: clean_opt_f64(f.p5_fps, 0.0, 360.0),
        dropped_frames: f.dropped_frames.map(|n| n.min(100_000)),
        long_task_count: f.long_task_count.map(|n| n.min(100_000)),
        max_long_task_ms: clean_opt_f64(f.max_long_task_ms, 0.0, 60_000.0),
        total_blocking_time_ms: clean_opt_f64(f.total_blocking_time_ms, 0.0, 600_000.0),
        cls_score: clean_opt_f64_scale(f.cls_score, 0.0, 100.0, 1000.0),
        inp_ms: clean_opt_f64(f.inp_ms, 0.0, 60_000.0),
        dom_mutations_per_sec: clean_opt_f64(f.dom_mutations_per_sec, 0.0, 1_000_000.0),
        js_heap_mb: clean_opt_f64(f.js_heap_mb, 0.0, 65_536.0),
        js_heap_delta_mb: clean_opt_f64(f.js_heap_delta_mb, -65_536.0, 65_536.0),
    }
}

fn sanitize_backend(b: BackendPerfMetrics) -> BackendPerfMetrics {
    BackendPerfMetrics {
        target_label: b
            .target_label
            .map(|s| clamp_str(s.trim().to_owned(), 120))
            .filter(|s| !s.is_empty()),
        sample_count: b.sample_count.map(|n| n.min(1_000_000)),
        p50_ms: clean_opt_f64(b.p50_ms, 0.0, 600_000.0),
        p95_ms: clean_opt_f64(b.p95_ms, 0.0, 600_000.0),
        p99_ms: clean_opt_f64(b.p99_ms, 0.0, 600_000.0),
        max_ms: clean_opt_f64(b.max_ms, 0.0, 600_000.0),
        error_rate_pct: clean_opt_f64(b.error_rate_pct, 0.0, 100.0),
        throughput_rps: clean_opt_f64(b.throughput_rps, 0.0, 10_000_000.0),
        payload_bytes: b.payload_bytes,
        db_query_count: b.db_query_count.map(|n| n.min(1_000_000)),
        n_plus_one_count: b.n_plus_one_count.map(|n| n.min(100_000)),
        io_wait_ms: clean_opt_f64(b.io_wait_ms, 0.0, 600_000.0),
    }
}

fn sanitize_hotspots(raw: Vec<PerfHotspot>) -> Vec<PerfHotspot> {
    raw.into_iter()
        .take(MAX_HOTSPOTS)
        .filter_map(|h| {
            let name = clamp_str(h.name.trim().to_owned(), 96);
            if name.is_empty() {
                return None;
            }
            Some(PerfHotspot {
                name,
                kind: clamp_str(h.kind.trim().to_ascii_lowercase(), 32),
                location: h
                    .location
                    .map(|s| clamp_str(s.trim().to_owned(), 160))
                    .filter(|s| !s.is_empty()),
                count: h.count,
                avg_ms: clean_opt_f64(h.avg_ms, 0.0, 600_000.0),
                max_ms: clean_opt_f64(h.max_ms, 0.0, 600_000.0),
                impact_summary: clamp_str(h.impact_summary.trim().to_owned(), 240),
            })
        })
        .collect()
}

fn sanitize_memory_samples(raw: Vec<MemorySamplePoint>) -> Vec<MemorySamplePoint> {
    let mut pts: Vec<MemorySamplePoint> = raw
        .into_iter()
        .filter(|p| p.elapsed_sec.is_finite() && p.rss_mb.is_finite() && p.elapsed_sec >= 0.0 && p.rss_mb >= 0.0)
        .map(|p| MemorySamplePoint {
            elapsed_sec: (p.elapsed_sec.min(86_400.0) * 100.0).round() / 100.0,
            rss_mb: (p.rss_mb.min(1_048_576.0) * 100.0).round() / 100.0,
        })
        .take(MAX_MEMORY_SAMPLES)
        .collect();
    pts.sort_by(|a, b| a.elapsed_sec.total_cmp(&b.elapsed_sec));
    pts
}

/// Computes an honest Ordinary Least Squares (OLS) memory slope from steady-state samples.
/// Never guesses when fewer than 3 samples or < 5 seconds of elapsed time are available.
pub fn analyze_memory_slope(samples: &[MemorySamplePoint]) -> Option<MemoryAutopsySummary> {
    if samples.is_empty() {
        return None;
    }
    let start_mb = samples.first().map(|p| p.rss_mb).unwrap_or(0.0);
    let end_mb = samples.last().map(|p| p.rss_mb).unwrap_or(start_mb);
    let peak_mb = samples
        .iter()
        .map(|p| p.rss_mb)
        .fold(start_mb, f64::max);
    let t0 = samples.first().map(|p| p.elapsed_sec).unwrap_or(0.0);
    let t1 = samples.last().map(|p| p.elapsed_sec).unwrap_or(t0);
    let duration_sec = (t1 - t0).max(0.0);

    if samples.len() < 3 || duration_sec < 5.0 {
        return Some(MemoryAutopsySummary {
            sample_count: samples.len(),
            duration_sec: (duration_sec * 10.0).round() / 10.0,
            start_mb,
            end_mb,
            peak_mb,
            slope_mb_per_hour: None,
            verdict: MemoryLeakVerdict::Unknown,
            summary: format!(
                "仅采集 {} 个内存点（跨度 {:.1}s），样本不足以判定是否泄漏（至少需 3 点且 ≥5s）",
                samples.len(),
                duration_sec
            ),
        });
    }

    let n = samples.len() as f64;
    let mean_x = samples.iter().map(|p| p.elapsed_sec).sum::<f64>() / n;
    let mean_y = samples.iter().map(|p| p.rss_mb).sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for p in samples {
        let dx = p.elapsed_sec - mean_x;
        let dy = p.rss_mb - mean_y;
        num += dx * dy;
        den += dx * dx;
    }
    let slope_per_sec = if den > 1e-9 { num / den } else { 0.0 };
    let slope_mb_per_hour = ((slope_per_sec * 3600.0) * 10.0).round() / 10.0;
    let net_growth = end_mb - start_mb;

    let (verdict, summary) = if slope_mb_per_hour >= 15.0 && net_growth >= 1.5 {
        (
            MemoryLeakVerdict::Leaking,
            format!(
                "稳态内存持续爬坡 +{slope_mb_per_hour:.1} MB/h（{start_mb:.1} → {end_mb:.1} MB，峰值 {peak_mb:.1} MB），疑似未释放缓存/监听器泄漏"
            ),
        )
    } else if slope_mb_per_hour >= 5.0 && net_growth >= 0.8 {
        (
            MemoryLeakVerdict::Watch,
            format!(
                "内存缓慢抬升 +{slope_mb_per_hour:.1} MB/h（{start_mb:.1} → {end_mb:.1} MB），建议延长采样确认是否回落"
            ),
        )
    } else {
        (
            MemoryLeakVerdict::Stable,
            format!(
                "稳态内存平稳（{start_mb:.1} → {end_mb:.1} MB，斜率 {slope_mb_per_hour:+.1} MB/h），未见持续爬坡泄漏"
            ),
        )
    };

    Some(MemoryAutopsySummary {
        sample_count: samples.len(),
        duration_sec: (duration_sec * 10.0).round() / 10.0,
        start_mb,
        end_mb,
        peak_mb,
        slope_mb_per_hour: Some(slope_mb_per_hour),
        verdict,
        summary,
    })
}

pub fn perf_autopsies_path(usage_dir: &Path) -> PathBuf {
    usage_dir.join("mesh").join(PERF_AUTOPSIES_FILE)
}

fn load_file_locked(usage_dir: &Path) -> PerfAutopsiesFile {
    let path = perf_autopsies_path(usage_dir);
    read_json_bounded::<PerfAutopsiesFile>(&path, MAX_MESH_JSON_BYTES, true)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn load_perf_autopsies(usage_dir: &Path, project_id: Option<&str>) -> Vec<PerfAutopsyRun> {
    let mut list = load_file_locked(usage_dir).runs;
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        list.retain(|r| r.project_id == pid);
    }
    list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    list
}

fn short_hash_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut hex = String::with_capacity(10);
    for b in &digest[..5] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn derive_perf_group_key(
    pid: &str,
    explicit: Option<&str>,
    url_or_command: Option<&str>,
    title: Option<&str>,
) -> String {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return sanitize_safe_key(raw);
    }
    if let Some(raw_url) = url_or_command.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(after_scheme) = raw_url
            .strip_prefix("http://")
            .or_else(|| raw_url.strip_prefix("https://"))
        {
            let path_part = match after_scheme.find('/') {
                Some(idx) => &after_scheme[idx..],
                None => "/",
            };
            let clean_path = path_part
                .split(['?', '#'])
                .next()
                .unwrap_or("/")
                .trim_matches('/');
            if clean_path.is_empty() {
                return "http-root".to_owned();
            }
            let slug = sanitize_safe_key(clean_path);
            if !slug.is_empty() && slug != "item" {
                return sanitize_safe_key(&format!("http-{slug}"));
            }
            return format!("http-{}", short_hash_hex(clean_path));
        }
        let slug = sanitize_safe_key(raw_url);
        if !slug.is_empty() && slug != "item" {
            return sanitize_safe_key(&format!("cmd-{slug}"));
        }
        return format!("cmd-{}", short_hash_hex(raw_url));
    }
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        let ascii_slug: String = t
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect();
        let compact = ascii_slug.trim_matches('-');
        if compact.len() >= 3 {
            return sanitize_safe_key(&format!("perf-{compact}"));
        }
        return format!("perf-{}", short_hash_hex(t));
    }
    format!("perf-{}", sanitize_safe_key(pid))
}

pub fn record_perf_autopsy(
    usage_dir: &Path,
    input: RecordPerfAutopsyInput,
) -> Result<PerfAutopsyRun, String> {
    let pid = validate_safe_segment(input.project_id.trim(), true)?;
    let path = perf_autopsies_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let now = now_iso();
        let group_key = derive_perf_group_key(
            &pid,
            input.group_key.as_deref(),
            input.url_or_command.as_deref(),
            input.title.as_deref(),
        );
        let phase = input.phase.unwrap_or_default();
        let resolved_id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                let candidate =
                    validate_safe_segment(raw, true).unwrap_or_else(|_| sanitize_safe_key(raw));
                if file
                    .runs
                    .iter()
                    .any(|r| r.id == candidate && r.project_id != pid)
                {
                    sanitize_safe_key(&format!("{candidate}-{}", short_hash_hex(&pid)))
                } else {
                    candidate
                }
            }
            None => {
                let phase_tag = match phase {
                    PerfPhase::Before => "before",
                    PerfPhase::After => "after",
                    PerfPhase::Baseline => "base",
                    PerfPhase::Spot => "spot",
                };
                let base = format!("pa-{group_key}-{phase_tag}");
                let mut candidate = base.clone();
                let mut n = 2usize;
                while file.runs.iter().any(|r| r.id == candidate) {
                    candidate = format!("{base}-{n}");
                    n += 1;
                }
                candidate
            }
        };

        let existing_created = file
            .runs
            .iter()
            .find(|r| r.id == resolved_id && r.project_id == pid)
            .map(|r| r.created_at.clone());
        let memory_samples = sanitize_memory_samples(input.memory_samples);
        let memory_summary = analyze_memory_slope(&memory_samples);
        let frontend = input.frontend.map(sanitize_frontend);
        let backend = input.backend.map(sanitize_backend);
        let domain = input.domain.unwrap_or_else(|| match (frontend.is_some(), backend.is_some()) {
            (true, false) => PerfDomain::Frontend,
            (false, true) => PerfDomain::Backend,
            _ => PerfDomain::Fullstack,
        });

        let run = PerfAutopsyRun {
            id: resolved_id.clone(),
            project_id: pid,
            group_key,
            title: input
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| clamp_str(s.to_owned(), 96))
                .unwrap_or_else(|| "核心路径改前 / 改后性能验尸".to_owned()),
            domain,
            phase,
            provenance: input.provenance.unwrap_or_default(),
            branch: input
                .branch
                .map(|s| clamp_str(s.trim().to_owned(), 64))
                .filter(|s| !s.is_empty()),
            commit_sha: input
                .commit_sha
                .map(|s| clamp_str(s.trim().to_owned(), 40))
                .filter(|s| !s.is_empty()),
            source_agent: input
                .source_agent
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| clamp_str(s.to_owned(), 48))
                .unwrap_or_else(default_source_agent),
            url_or_command: input
                .url_or_command
                .map(|s| clamp_str(s.trim().to_owned(), 256))
                .filter(|s| !s.is_empty()),
            notes: input
                .notes
                .map(|s| clamp_str(s.trim().to_owned(), 480))
                .filter(|s| !s.is_empty()),
            frontend,
            backend,
            memory_samples,
            memory_summary,
            hotspots: sanitize_hotspots(input.hotspots),
            created_at: existing_created.unwrap_or_else(|| now.clone()),
            updated_at: now,
        };

        if let Some(pos) = file
            .runs
            .iter()
            .position(|r| r.id == resolved_id && r.project_id == run.project_id)
        {
            file.runs[pos] = run.clone();
        } else {
            file.runs.insert(0, run.clone());
        }
        file.runs.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        file.runs.truncate(MAX_PERF_RUNS);
        write_json_atomic(&path, &file)?;
        Ok(run)
    })
}

pub fn delete_perf_autopsy(usage_dir: &Path, run_id: &str) -> Result<bool, String> {
    let target = run_id.trim();
    if target.is_empty() {
        return Ok(false);
    }
    let path = perf_autopsies_path(usage_dir);
    with_file_lock(&path, || {
        let mut file = load_file_locked(usage_dir);
        let before = file.runs.len();
        file.runs.retain(|r| r.id != target);
        if file.runs.len() != before {
            write_json_atomic(&path, &file)?;
            return Ok(true);
        }
        Ok(false)
    })
}

fn push_delta(
    out: &mut Vec<PerfMetricDelta>,
    id: &str,
    label: &str,
    unit: &str,
    before: Option<f64>,
    after: Option<f64>,
    lower_is_better: bool,
) {
    if before.is_none() && after.is_none() {
        return;
    }
    let delta_pct = match (before, after) {
        (Some(b), Some(a)) if b.abs() > 1e-6 => Some((((a - b) / b.abs()) * 1000.0).round() / 10.0),
        (Some(0.0), Some(0.0)) => Some(0.0),
        _ => None,
    };
    let status = match (before, after, delta_pct) {
        (_, _, Some(pct)) => {
            if lower_is_better {
                if pct <= -8.0 {
                    "improved"
                } else if pct >= 10.0 {
                    "regressed"
                } else {
                    "neutral"
                }
            } else if pct >= 8.0 {
                "improved"
            } else if pct <= -10.0 {
                "regressed"
            } else {
                "neutral"
            }
        }
        (Some(b), Some(a), None) if b.abs() <= 1e-6 && (a - b).abs() > 1e-6 => {
            if lower_is_better {
                if a > b { "regressed" } else { "improved" }
            } else if a > b {
                "improved"
            } else {
                "regressed"
            }
        }
        _ => "unknown",
    };
    out.push(PerfMetricDelta {
        id: id.to_owned(),
        label: label.to_owned(),
        unit: unit.to_owned(),
        before,
        after,
        delta_pct,
        lower_is_better,
        status: status.to_owned(),
    });
}

/// Synthesizes before/after Anti-Bluff Evidence Cards grouped by `(project_id, group_key)`.
pub fn build_perf_evidence_cards(runs: &[PerfAutopsyRun]) -> Vec<PerfEvidenceCard> {
    let mut grouped: BTreeMap<(String, String), Vec<&PerfAutopsyRun>> = BTreeMap::new();
    for r in runs {
        grouped
            .entry((r.project_id.clone(), r.group_key.clone()))
            .or_default()
            .push(r);
    }

    let mut cards = Vec::new();
    for ((project_id, group_key), mut group) in grouped {
        group.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        let before_runs: Vec<&PerfAutopsyRun> = group
            .iter()
            .copied()
            .filter(|r| matches!(r.phase, PerfPhase::Before | PerfPhase::Baseline))
            .collect();
        let after_runs: Vec<&PerfAutopsyRun> = group
            .iter()
            .copied()
            .filter(|r| matches!(r.phase, PerfPhase::After | PerfPhase::Spot))
            .collect();
        let before = before_runs.first().copied();
        let after = after_runs.first().copied();

        let primary = after.or(before).unwrap_or(group[0]);
        let bf = before_runs.iter().find_map(|r| r.frontend.as_ref());
        let af = after_runs.iter().find_map(|r| r.frontend.as_ref());
        let bb = before_runs.iter().find_map(|r| r.backend.as_ref());
        let ab = after_runs.iter().find_map(|r| r.backend.as_ref());

        let mut deltas = Vec::new();
        push_delta(&mut deltas, "avg_fps", "平均帧率 FPS", "fps", bf.and_then(|x| x.avg_fps), af.and_then(|x| x.avg_fps), false);
        push_delta(&mut deltas, "max_long_task_ms", "最长主线程阻塞", "ms", bf.and_then(|x| x.max_long_task_ms), af.and_then(|x| x.max_long_task_ms), true);
        push_delta(&mut deltas, "cls_score", "布局抖动 CLS", "", bf.and_then(|x| x.cls_score), af.and_then(|x| x.cls_score), true);
        push_delta(&mut deltas, "p50_ms", "后端 p50 耗时", "ms", bb.and_then(|x| x.p50_ms), ab.and_then(|x| x.p50_ms), true);
        push_delta(&mut deltas, "p95_ms", "后端 p95 尾部耗时", "ms", bb.and_then(|x| x.p95_ms), ab.and_then(|x| x.p95_ms), true);
        push_delta(&mut deltas, "db_query_count", "单次路径查库数", "次", bb.and_then(|x| x.db_query_count.map(f64::from)), ab.and_then(|x| x.db_query_count.map(f64::from)), true);
        push_delta(&mut deltas, "error_rate_pct", "接口错误率", "%", bb.and_then(|x| x.error_rate_pct), ab.and_then(|x| x.error_rate_pct), true);

        let mut flags = Vec::new();
        if before.is_none() || after.is_none() {
            flags.push(AntiBluffFlag {
                id: "missing-pair".to_owned(),
                severity: "warn".to_owned(),
                title: "缺少完整改前 / 改后对照".to_owned(),
                detail: "单侧跑分不能证明改动变快；请补采另一侧基线以生成真实前后对比证据。".to_owned(),
            });
        }
        let has_synthetic = group.iter().any(|r| r.provenance == PerfProvenance::Synthetic);
        if has_synthetic {
            flags.push(AntiBluffFlag {
                id: "synthetic-provenance".to_owned(),
                severity: "warn".to_owned(),
                title: "包含合成/演示样本（禁止宣称实测提速）".to_owned(),
                detail: "当前数据含合成样本，仅用于熟悉流程，不可替代本机真实路径压测结论。".to_owned(),
            });
        }
        if let Some(sc) = ab.and_then(|x| x.sample_count) {
            if sc < 5 {
                flags.push(AntiBluffFlag {
                    id: "low-sample-count".to_owned(),
                    severity: "warn".to_owned(),
                    title: format!("后端样本量偏少（仅 {sc} 次）"),
                    detail: "低于 5 次的接口采样受冷启动与抖动影响极大，建议至少跑 10 次以上。".to_owned(),
                });
            }
        }
        if let Some(err_pct) = ab.and_then(|x| x.error_rate_pct) {
            let before_err = bb.and_then(|x| x.error_rate_pct).unwrap_or(0.0);
            if err_pct > 0.0 && (err_pct >= 1.0 || err_pct > before_err) {
                flags.push(AntiBluffFlag {
                    id: "backend-error-rate".to_owned(),
                    severity: "critical".to_owned(),
                    title: format!("后端接口存在 {err_pct:.1}% 报错失败"),
                    detail: "快失败或 5xx 报错绝不等于性能优化；请先消除接口错误后再复测延迟。".to_owned(),
                });
            }
        }
        if let (Some(bp95), Some(ap95)) = (bb.and_then(|x| x.p95_ms), ab.and_then(|x| x.p95_ms)) {
            if bp95 > 0.0 && ap95 > bp95 * 1.10 {
                let pct = ((ap95 - bp95) / bp95) * 100.0;
                flags.push(AntiBluffFlag {
                    id: "p95-regression".to_owned(),
                    severity: "critical".to_owned(),
                    title: format!("后端 p95 尾部耗时反升 +{pct:.1}%"),
                    detail: format!("改前 {bp95:.1}ms → 改后 {ap95:.1}ms，高分位尾延迟恶化，宣称提速不成立。"),
                });
            }
        }
        if let Some(lt) = af.and_then(|x| x.max_long_task_ms) {
            if lt > 50.0 {
                flags.push(AntiBluffFlag {
                    id: "frontend-long-task".to_owned(),
                    severity: if lt > 120.0 { "critical" } else { "warn" }.to_owned(),
                    title: format!("前端主线程存在 {lt:.0}ms 长任务"),
                    detail: "超过 50ms 的同步脚本或大列表重渲染会直接导致交互掉帧卡顿。".to_owned(),
                });
            }
        }
        if let Some(fps) = af.and_then(|x| x.avg_fps) {
            if fps < 50.0 {
                flags.push(AntiBluffFlag {
                    id: "frontend-low-fps".to_owned(),
                    severity: "critical".to_owned(),
                    title: format!("前端渲染帧率偏低（{fps:.1} fps）"),
                    detail: "低于 50 fps 时滑动与弹簧动效肉眼可感知卡顿，请排查重排或高频重渲染。".to_owned(),
                });
            }
        }
        if let Some(cls) = af.and_then(|x| x.cls_score) {
            if cls > 0.1 {
                flags.push(AntiBluffFlag {
                    id: "frontend-cls".to_owned(),
                    severity: "warn".to_owned(),
                    title: format!("布局抖动 CLS 偏高（{cls:.3}）"),
                    detail: "超过 0.10 说明加载或交互时元素发生可见位移跳动，请预留尺寸骨架。".to_owned(),
                });
            }
        }
        if let Some(n1) = ab.and_then(|x| x.n_plus_one_count) {
            if n1 > 0 {
                flags.push(AntiBluffFlag {
                    id: "backend-n-plus-one".to_owned(),
                    severity: "critical".to_owned(),
                    title: format!("检测到 {n1} 处疑似 N+1 循环查库/IO"),
                    detail: "循环内逐条查询或同步读写磁盘会在数据量放大后呈线性雪崩，请改为批量查询/缓存。".to_owned(),
                });
            }
        }
        let mem_summary = after_runs
            .iter()
            .find_map(|r| r.memory_summary.clone())
            .or_else(|| before_runs.iter().find_map(|r| r.memory_summary.clone()));
        if let Some(ref mem) = mem_summary {
            if mem.verdict == MemoryLeakVerdict::Leaking {
                flags.push(AntiBluffFlag {
                    id: "memory-slope-leak".to_owned(),
                    severity: "critical".to_owned(),
                    title: format!(
                        "稳态内存持续爬坡 +{} MB/h",
                        mem.slope_mb_per_hour.unwrap_or(0.0)
                    ),
                    detail: mem.summary.clone(),
                });
            }
        }

        let critical_cnt = flags.iter().filter(|f| f.severity == "critical").count();
        let has_error_flag = critical_cnt > 0;
        let improved_cnt = deltas.iter().filter(|d| d.status == "improved").count();
        let regressed_cnt = deltas.iter().filter(|d| d.status == "regressed").count();

        let verdict = if before.is_none() || after.is_none() {
            if has_error_flag {
                PerfEvidenceVerdict::Regressed
            } else {
                PerfEvidenceVerdict::InsufficientEvidence
            }
        } else if has_error_flag || regressed_cnt > 0 {
            if improved_cnt > 0 && !has_error_flag {
                PerfEvidenceVerdict::Mixed
            } else {
                PerfEvidenceVerdict::Regressed
            }
        } else if has_synthetic {
            PerfEvidenceVerdict::InsufficientEvidence
        } else if improved_cnt > 0 {
            PerfEvidenceVerdict::VerifiedFaster
        } else {
            PerfEvidenceVerdict::Mixed
        };

        let headline = match verdict {
            PerfEvidenceVerdict::VerifiedFaster => {
                format!("实测提速成立（{improved_cnt} 项核心指标明显变好，0 项高危回退）")
            }
            PerfEvidenceVerdict::Regressed => {
                format!(
                    "存在性能回退或泄漏（{critical_cnt} 项高危告警，{regressed_cnt} 项指标恶化）"
                )
            }
            PerfEvidenceVerdict::Mixed => {
                "改前改后变化有限或喜忧参半，请重点核对尾部延迟与热点".to_owned()
            }
            PerfEvidenceVerdict::InsufficientEvidence => {
                if has_synthetic {
                    "包含合成演示样本，需以本机实测替代后方可签发提速结论".to_owned()
                } else {
                    "证据不足：缺少完整改前/改后实测对照".to_owned()
                }
            }
        };

        let mut summary_parts = Vec::new();
        for d in &deltas {
            if let (Some(b), Some(a)) = (d.before, d.after) {
                if let Some(pct) = d.delta_pct {
                    summary_parts.push(format!("{}: {b}{u} → {a}{u} ({pct:+.1}%)", d.label, u = d.unit));
                } else {
                    summary_parts.push(format!("{}: {b}{u} → {a}{u}", d.label, u = d.unit));
                }
            }
        }
        let plain_summary = if summary_parts.is_empty() {
            "当前仅记录了单侧指标，补全改前与改后两轮采样即可自动产出防忽悠涨跌结论。".to_owned()
        } else {
            summary_parts.join(" · ")
        };

        let mut top_hotspots = primary.hotspots.clone();
        top_hotspots.truncate(5);

        let mut prompt_lines = vec![
            format!("【Helm 性能验尸整改单】{}", primary.title),
            format!("- 结论：{} — {}", headline, plain_summary),
        ];
        for f in flags
            .iter()
            .filter(|x| x.severity == "critical" || x.severity == "error" || x.severity == "warn")
        {
            prompt_lines.push(format!("- [{}] {}：{}", f.severity.to_uppercase(), f.title, f.detail));
        }
        for hs in &top_hotspots {
            prompt_lines.push(format!(
                "- 热点 `{}`（{}）{}：{}",
                hs.name,
                hs.kind,
                hs.location.as_deref().map(|l| format!(" @ {l}")).unwrap_or_default(),
                hs.impact_summary
            ));
        }
        prompt_lines.push("- 验收要求：修复后请通过 `helm --cli perf probe` 或 `helm_perf_autopsy_record` 回传改后实测数据（不少于 10 次样本），确认 p95 耗时、长任务与稳态内存斜率全部达标。".to_owned());

        cards.push(PerfEvidenceCard {
            group_key,
            project_id,
            title: primary.title.clone(),
            domain: primary.domain,
            verdict,
            headline,
            plain_summary,
            before_run_id: before.map(|r| r.id.clone()),
            after_run_id: after.map(|r| r.id.clone()),
            before_provenance: before.map(|r| r.provenance),
            after_provenance: after.map(|r| r.provenance),
            deltas,
            anti_bluff_flags: flags,
            memory_summary: mem_summary,
            top_hotspots,
            agent_fix_prompt: prompt_lines.join("\n"),
            updated_at: primary.updated_at.clone(),
        });
    }

    cards.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    cards
}

/// Publishes a Performance Autopsy evidence card as an actionable Finding in Workspace Bus
/// and optionally records a durable prevention rule into Project Lessons Memory.
pub fn dispatch_perf_evidence_to_agent(
    usage_dir: &Path,
    project_id: &str,
    group_key: &str,
    record_lesson: bool,
) -> Result<PerfDispatchResult, String> {
    let pid = validate_safe_segment(project_id.trim(), true)?;
    let runs = load_perf_autopsies(usage_dir, Some(&pid));
    let cards = build_perf_evidence_cards(&runs);
    let card = cards
        .into_iter()
        .find(|c| c.group_key == group_key)
        .ok_or_else(|| "PERF_EVIDENCE_GROUP_NOT_FOUND".to_owned())?;

    let lesson_cat = match card.domain {
        PerfDomain::Frontend => LessonCategory::Motion,
        PerfDomain::Backend | PerfDomain::Fullstack => LessonCategory::Backend,
    };

    let lesson = if record_lesson {
        let symptom = format!("性能验尸发现：{}（{}）", card.title, card.headline);
        let rule = card
            .anti_bluff_flags
            .iter()
            .find(|f| f.severity == "critical" || f.severity == "error" || f.severity == "warn")
            .map(|f| format!("避免{}：{}", f.title, f.detail))
            .unwrap_or_else(|| format!("关键路径 `{}` 须附带改前/改后实测证据且零回退", card.title));
        let trigger_paths: Vec<String> = card
            .top_hotspots
            .iter()
            .filter_map(|h| h.location.clone())
            .take(3)
            .collect();
        Some(add_lesson(
            usage_dir,
            AddLessonInput {
                id: None,
                scope: Some(LessonScope::Project),
                project_id: Some(pid.clone()),
                category: Some(lesson_cat),
                trigger_paths,
                symptom,
                rule,
                source_agent: Some("perf-autopsy".to_owned()),
                source_session: card.after_run_id.clone().or_else(|| card.before_run_id.clone()),
            },
        )?)
    } else {
        None
    };

    let priority = if card.verdict == PerfEvidenceVerdict::Regressed {
        WorkspacePriority::P1
    } else {
        WorkspacePriority::P2
    };
    let finding = upsert_workspace_item(
        usage_dir,
        UpsertWorkspaceInput {
            id: Some(format!("perf-{}", sanitize_safe_key(&card.group_key))),
            project_id: pid,
            project_name: None,
            worktree_id: None,
            target_page: Some(SurfacePageId::ProjectsBoard),
            slot: Some(SurfaceSlot::Main),
            kind: Some(WorkspaceItemKind::Finding),
            title: format!("性能验尸：{} — {}", card.title, card.headline),
            summary: Some(card.plain_summary.clone()),
            status: Some(WorkspaceItemStatus::Active),
            priority: Some(priority),
            source_agent: "perf-autopsy".to_owned(),
            session_ref: card.after_run_id.clone(),
            tags: vec!["perf-autopsy".to_owned(), card.group_key.clone()],
            pinned: Some(false),
            order: None,
            finding: Some(FindingPayload {
                category: Some(match card.domain {
                    PerfDomain::Frontend => "frontend-perf".to_owned(),
                    PerfDomain::Backend => "backend-perf".to_owned(),
                    PerfDomain::Fullstack => "fullstack-perf".to_owned(),
                }),
                file: card.top_hotspots.first().and_then(|h| h.location.clone()),
                line: None,
                observed: Some(card.plain_summary.clone()),
                expected: Some("关键路径 p95 耗时、前端帧率/长任务与稳态内存斜率均达标且优于改前基线".to_owned()),
                suggested_fix: Some(card.agent_fix_prompt.clone()),
                promoted_lesson_id: lesson.as_ref().map(|l| l.id.clone()),
                ..Default::default()
            }),
            plan: None,
            decision: None,
            consensus: None,
            todo: None,
            blocks: Vec::new(),
        },
    )?;

    Ok(PerfDispatchResult {
        finding,
        lesson,
        agent_prompt: card.agent_fix_prompt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lessons::load_lessons;
    use crate::workspace_bus::mesh_data_revision_stamp;
    use tempfile::tempdir;

    #[test]
    fn ols_memory_slope_distinguishes_stable_leaking_and_insufficient_samples() {
        let too_few = vec![
            MemorySamplePoint { elapsed_sec: 0.0, rss_mb: 100.0 },
            MemorySamplePoint { elapsed_sec: 2.0, rss_mb: 105.0 },
        ];
        let u = analyze_memory_slope(&too_few).unwrap();
        assert_eq!(u.verdict, MemoryLeakVerdict::Unknown);
        assert!(u.slope_mb_per_hour.is_none());

        let flat = vec![
            MemorySamplePoint { elapsed_sec: 0.0, rss_mb: 120.0 },
            MemorySamplePoint { elapsed_sec: 30.0, rss_mb: 120.4 },
            MemorySamplePoint { elapsed_sec: 60.0, rss_mb: 119.9 },
            MemorySamplePoint { elapsed_sec: 90.0, rss_mb: 120.1 },
        ];
        let s = analyze_memory_slope(&flat).unwrap();
        assert_eq!(s.verdict, MemoryLeakVerdict::Stable);

        // +1 MB per 60s = +60 MB/h -> Leaking
        let leaking = vec![
            MemorySamplePoint { elapsed_sec: 0.0, rss_mb: 120.0 },
            MemorySamplePoint { elapsed_sec: 60.0, rss_mb: 121.0 },
            MemorySamplePoint { elapsed_sec: 120.0, rss_mb: 122.0 },
            MemorySamplePoint { elapsed_sec: 180.0, rss_mb: 123.0 },
        ];
        let l = analyze_memory_slope(&leaking).unwrap();
        assert_eq!(l.verdict, MemoryLeakVerdict::Leaking);
        assert!(l.slope_mb_per_hour.unwrap() > 55.0);
    }

    #[test]
    fn anti_bluff_card_detects_p95_regression_n_plus_one_and_dispatches_to_agent_and_lessons() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        std::fs::create_dir_all(&usage).unwrap();

        let rev0 = mesh_data_revision_stamp(&usage);
        record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-api".to_owned(),
                group_key: Some("orders-list".to_owned()),
                title: Some("订单列表接口验尸".to_owned()),
                phase: Some(PerfPhase::Before),
                provenance: Some(PerfProvenance::Measured),
                backend: Some(BackendPerfMetrics {
                    sample_count: Some(20),
                    p50_ms: Some(42.0),
                    p95_ms: Some(80.0),
                    db_query_count: Some(3),
                    n_plus_one_count: Some(0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();

        // Single-sided run must report InsufficientEvidence
        let single_cards = build_perf_evidence_cards(&load_perf_autopsies(&usage, Some("proj-api")));
        assert_eq!(single_cards[0].verdict, PerfEvidenceVerdict::InsufficientEvidence);
        assert!(single_cards[0].anti_bluff_flags.iter().any(|f| f.id == "missing-pair"));

        // After run claims lower p50 (35ms) but regresses p95 (130ms) + triggers N+1 + leaks memory
        record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-api".to_owned(),
                group_key: Some("orders-list".to_owned()),
                title: Some("订单列表接口验尸".to_owned()),
                phase: Some(PerfPhase::After),
                provenance: Some(PerfProvenance::Measured),
                backend: Some(BackendPerfMetrics {
                    sample_count: Some(20),
                    p50_ms: Some(35.0),
                    p95_ms: Some(130.0),
                    db_query_count: Some(42),
                    n_plus_one_count: Some(1),
                    ..Default::default()
                }),
                memory_samples: vec![
                    MemorySamplePoint { elapsed_sec: 0.0, rss_mb: 150.0 },
                    MemorySamplePoint { elapsed_sec: 60.0, rss_mb: 152.0 },
                    MemorySamplePoint { elapsed_sec: 120.0, rss_mb: 154.0 },
                ],
                hotspots: vec![PerfHotspot {
                    name: "loadOrderItems".to_owned(),
                    kind: "n_plus_one".to_owned(),
                    location: Some("src/orders/repo.ts:88".to_owned()),
                    count: Some(40),
                    avg_ms: Some(2.4),
                    max_ms: Some(9.1),
                    impact_summary: "循环内逐条查询明细导致 p95 飙升".to_owned(),
                }],
                ..Default::default()
            },
        )
        .unwrap();
        assert_ne!(mesh_data_revision_stamp(&usage), rev0);

        let cards = build_perf_evidence_cards(&load_perf_autopsies(&usage, Some("proj-api")));
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].verdict, PerfEvidenceVerdict::Regressed);
        assert!(cards[0].anti_bluff_flags.iter().any(|f| f.id == "p95-regression"));
        assert!(cards[0].anti_bluff_flags.iter().any(|f| f.id == "backend-n-plus-one"));
        assert!(cards[0].anti_bluff_flags.iter().any(|f| f.id == "memory-slope-leak"));

        let dispatched = dispatch_perf_evidence_to_agent(&usage, "proj-api", "orders-list", true).unwrap();
        assert!(dispatched.lesson.is_some());
        assert!(dispatched.agent_prompt.contains("[CRITICAL]"));
        assert!(dispatched.agent_prompt.contains("后端 p95 尾部耗时反升"));
        assert!(dispatched.agent_prompt.contains("loadOrderItems"));
        assert_eq!(load_lessons(&usage, Some("proj-api"), None).len(), 1);
    }

    #[test]
    fn fast_fail_error_rate_zero_baseline_and_synthetic_cannot_pass_as_verified_faster() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        std::fs::create_dir_all(&usage).unwrap();

        // 1. Fast-failing 50% error rate with lower p50/p95 must be flagged Regressed (not VerifiedFaster)
        record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-ff".to_owned(),
                group_key: Some("checkout".to_owned()),
                phase: Some(PerfPhase::Before),
                provenance: Some(PerfProvenance::Measured),
                frontend: Some(FrontendPerfMetrics {
                    cls_score: Some(0.0),
                    ..Default::default()
                }),
                backend: Some(BackendPerfMetrics {
                    sample_count: Some(10),
                    p50_ms: Some(40.0),
                    p95_ms: Some(80.0),
                    error_rate_pct: Some(0.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
        let after_run = record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-ff".to_owned(),
                group_key: Some("checkout".to_owned()),
                phase: Some(PerfPhase::After),
                provenance: Some(PerfProvenance::Measured),
                frontend: Some(FrontendPerfMetrics {
                    cls_score: Some(0.008),
                    ..Default::default()
                }),
                backend: Some(BackendPerfMetrics {
                    sample_count: Some(10),
                    p50_ms: Some(4.0),
                    p95_ms: Some(6.0),
                    error_rate_pct: Some(50.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(after_run.frontend.as_ref().unwrap().cls_score, Some(0.008));

        let cards = build_perf_evidence_cards(&load_perf_autopsies(&usage, Some("proj-ff")));
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].verdict, PerfEvidenceVerdict::Regressed);
        let err_flag = cards[0]
            .anti_bluff_flags
            .iter()
            .find(|f| f.id == "backend-error-rate")
            .expect("must emit backend-error-rate flag");
        assert_eq!(err_flag.severity, "critical");
        let cls_delta = cards[0]
            .deltas
            .iter()
            .find(|d| d.id == "cls_score")
            .expect("must use cls_score delta id");
        assert_eq!(cls_delta.status, "regressed");
        let err_delta = cards[0]
            .deltas
            .iter()
            .find(|d| d.id == "error_rate_pct")
            .expect("must use error_rate_pct delta id");
        assert_eq!(err_delta.status, "regressed");
        assert!(cards[0].agent_fix_prompt.contains("[CRITICAL]"));
        assert!(cards[0].agent_fix_prompt.contains("报错失败"));

        // 2. Synthetic provenance can never be signed off as VerifiedFaster
        record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-syn".to_owned(),
                group_key: Some("demo-api".to_owned()),
                phase: Some(PerfPhase::Before),
                provenance: Some(PerfProvenance::Synthetic),
                backend: Some(BackendPerfMetrics {
                    sample_count: Some(10),
                    p50_ms: Some(120.0),
                    p95_ms: Some(200.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
        record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-syn".to_owned(),
                group_key: Some("demo-api".to_owned()),
                phase: Some(PerfPhase::After),
                provenance: Some(PerfProvenance::Synthetic),
                backend: Some(BackendPerfMetrics {
                    sample_count: Some(10),
                    p50_ms: Some(30.0),
                    p95_ms: Some(50.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
        let syn_cards = build_perf_evidence_cards(&load_perf_autopsies(&usage, Some("proj-syn")));
        assert_eq!(syn_cards[0].verdict, PerfEvidenceVerdict::InsufficientEvidence);
    }

    #[test]
    fn blank_group_key_derives_distinct_groups_by_url_isolates_projects_and_merges_domains() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        std::fs::create_dir_all(&usage).unwrap();

        let r_orders = record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-a".to_owned(),
                url_or_command: Some("http://127.0.0.1:4173/api/orders".to_owned()),
                phase: Some(PerfPhase::Before),
                backend: Some(BackendPerfMetrics { p95_ms: Some(120.0), ..Default::default() }),
                ..Default::default()
            },
        )
        .unwrap();
        let r_users = record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-a".to_owned(),
                url_or_command: Some("http://127.0.0.1:4173/api/users".to_owned()),
                phase: Some(PerfPhase::After),
                backend: Some(BackendPerfMetrics { p95_ms: Some(45.0), ..Default::default() }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_ne!(r_orders.group_key, r_users.group_key);

        // Same group receiving separate frontend and backend after runs retains both domains
        record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-a".to_owned(),
                group_key: Some("dual-flow".to_owned()),
                phase: Some(PerfPhase::After),
                frontend: Some(FrontendPerfMetrics { avg_fps: Some(59.0), ..Default::default() }),
                ..Default::default()
            },
        )
        .unwrap();
        record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                project_id: "proj-a".to_owned(),
                group_key: Some("dual-flow".to_owned()),
                phase: Some(PerfPhase::After),
                backend: Some(BackendPerfMetrics { p95_ms: Some(32.0), ..Default::default() }),
                ..Default::default()
            },
        )
        .unwrap();
        let cards_a = build_perf_evidence_cards(&load_perf_autopsies(&usage, Some("proj-a")));
        let dual = cards_a.iter().find(|c| c.group_key == "dual-flow").unwrap();
        assert!(dual.deltas.iter().any(|d| d.id == "avg_fps"));
        assert!(dual.deltas.iter().any(|d| d.id == "p95_ms"));

        // Explicit ID collision across two projects must never overwrite project A's run
        record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                id: Some("shared-id".to_owned()),
                project_id: "proj-a".to_owned(),
                group_key: Some("g-a".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        let rb = record_perf_autopsy(
            &usage,
            RecordPerfAutopsyInput {
                id: Some("shared-id".to_owned()),
                project_id: "proj-b".to_owned(),
                group_key: Some("g-b".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_ne!(rb.id, "shared-id");
        assert!(load_perf_autopsies(&usage, Some("proj-a")).iter().any(|r| r.id == "shared-id"));
    }
}
