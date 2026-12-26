//! Official built-in `helm-*` Agent skills pack, MCP skill resources, conflict-safe
//! multi-agent skill synchronizer, and opt-in local `helm.cmd` CLI wrapper helper.
//!
//! Safety invariants:
//! - Every built-in skill directory is strictly namespaced under `helm-*`.
//! - Non-`helm-*` directories in any Agent or shared `~/.agents/skills` root are NEVER touched.
//! - User local edits are detected via SHA-256 comparison against a persistent sync manifest
//!   and are NEVER silently overwritten unless the caller explicitly sets `force_overwrite = true`
//!   (in which case a timestamped backup is saved first under `<usage_dir>/mesh/config-backups/`).
//! - Symlinks along target skill paths are rejected.

use crate::mcp_adapters::{inspect_agent_mcp_statuses_with_env, ResolveEnv};
use crate::store_io::{
    read_json_bounded, with_file_lock, write_bytes_atomic, write_json_atomic, MAX_MESH_JSON_BYTES,
};
use project_workspace::display_path;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinSkillEntry {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub mcp_uri: String,
    pub sha256: String,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillFileStatus {
    Missing,
    Synced,
    Outdated,
    ModifiedLocally,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillTargetFileState {
    pub id: String,
    pub title: String,
    pub status: SkillFileStatus,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSyncTarget {
    pub target_id: String,
    pub label: String,
    pub agent_ids: Vec<String>,
    pub skills_dir: String,
    pub detected: bool,
    pub shared_namespace: bool,
    pub synced_count: usize,
    pub outdated_count: usize,
    pub missing_count: usize,
    pub modified_count: usize,
    pub skills: Vec<SkillTargetFileState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSyncReport {
    pub target_id: String,
    pub skills_dir: String,
    pub written: Vec<String>,
    pub unchanged: Vec<String>,
    pub skipped_modified: Vec<String>,
    pub backups: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliShimStatus {
    pub installed: bool,
    pub up_to_date: bool,
    pub shim_path: String,
    pub bin_dir: String,
    pub binary_path: String,
    pub direct_command: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SkillsSyncManifest {
    #[serde(default)]
    version: u32,
    /// Normalized lowercase target `SKILL.md` path -> last SHA-256 written by Helm.
    #[serde(default)]
    files: BTreeMap<String, String>,
}

struct BuiltinSkillDef {
    id: &'static str,
    title: &'static str,
    summary: &'static str,
    content: &'static str,
}

const BUILTIN_SKILL_DEFS: &[BuiltinSkillDef] = &[
    BuiltinSkillDef {
        id: "helm-workspace",
        title: "Helm 工作台与治理协作",
        summary: "教外部 Agent 用 helm CLI 或 Helm MCP 查项目契约、发计划与待拍板决策、跑检查并沉淀错题本。",
        content: r#"---
name: helm-workspace
description: "Use Helm CLI (`helm --cli`) or native Helm MCP tools to read project context, publish plans/decisions/findings/todos, run deterministic governance checks, and record project lessons."
---

# Helm Workspace Collaboration

Use this skill whenever the workspace is tracked by Helm (via Helm MCP tools or `helm.exe --cli` / `helm.cmd`).

## 1. Orient First (Before Editing)
- Call `helm_get_project_context` (MCP) or run `helm --cli project context --cwd "<repo>"`.
- Read:
  1. Active task contract (`goal`, allowed/forbidden paths, acceptance items).
  2. Active project lessons / pitfalls (`lessons[]`) — obey every matching rule.
  3. Pending human decisions or consensus style tokens.

## 2. Keep Human Decisions & Progress Visible
- Publish or update structured work items via `helm_workspace_upsert` or `helm --cli workspace upsert --stdin`:
  - `plan`: multi-step milestone checklists (`plan.steps[]`).
  - `decision`: concrete tradeoffs that need user sign-off (`status: "pending_human"`, 2-4 crisp options).
  - `finding`: verified defects or regressions (`priority: "p0"|"p1"|"p2"`).
  - `consensus`: agreed UI/architecture tokens and rules.
  - `todo`: concrete follow-ups without noise.
- Always pass `--file <path>` or `--stdin` for JSON payloads on Windows PowerShell to avoid quoting corruption.
- Read back user approvals/notes via `helm_workspace_query` or `helm --cli workspace query --cwd "<repo>"`.

## 3. Verify, Visual Hard Gate, Compare Studio & Lessons
- Run `helm_run_checks` or `helm --cli review checks --cwd "<repo>" --tier quick` before finishing.
- Extend project checks or storage hygiene natively via dual-track tools:
  - Code Checks: propose reusable check rules (`helm_check_rule_upsert`, starts `trusted=false` until the user approves in Helm) or publish live audit findings directly into Helm's Code Checks flow (`helm_check_report_upsert` / `helm_check_report_resolve`).
  - Storage & Artifacts: register safe worktree-relative cache rules (`helm_storage_rule_upsert`) or report reclaimable directories (`helm_storage_finding_upsert`, live disk size & process locks verified by Helm before human-confirmed cleanup).
- Inspect global telemetry & hot health signals (zero credentials, read-only):
  - `helm_quota_overview` / `helm_quota_alerts`, `helm_usage_stats`, `helm_usage_sources_health`, `helm_sessions_search` / `helm_session_detail`, `helm_app_health`, `helm_signals_list` / `helm_signals_ack` (or matching `helm --cli quota|stats|sources|sessions|health|signals`).
  - Watch `hotAlerts` returned on `helm_get_project_context`, subscribe to `helm://signals/inbox` / `helm://health/live` when supported, and proactively warn the user about runtime faults, low quota, or collector drift — never auto-edit code, delete files, or trust new commands without explicit human approval.
- Check or configure the project Visual Redline Hard Gate (`advisory | blocking`, 8 static UI/motion/a11y rules, turn-end Stop hook) via `helm_visual_gate_get` / `helm_visual_gate_set` or `helm --cli visual-gate status|scan|set --cwd "<repo>"`.
- Register or inspect local before/after visual comparison sessions via `helm_compare_session_list` / `helm_compare_session_upsert` or `helm --cli compare list|open --cwd "<repo>"` (strictly `localhost` / `127.0.0.1` / `[::1]` URLs only).
- Record or probe before/after frontend/backend performance telemetry (FPS, long tasks, p50/p95/p99, N+1 counts, steady-state memory slope) via `helm_perf_autopsy_list` / `helm_perf_autopsy_record` / `helm_perf_autopsy_probe` or `helm --cli perf list|record|probe --cwd "<repo>"` so Helm produces honest Anti-Bluff Evidence Cards.
- Whenever a real bug, UI rejection, or environment trap is uncovered and fixed, record a concise prevention rule via `helm_lesson_add` / `helm_finding_promote_lesson` or `helm --cli lesson add --stdin` / `helm --cli compare promote-lesson --id <finding_id>` so future sessions and Agents do not repeat it.

## Hard Rules
- Never fabricate unknown metrics, token limits, or prices (use `null` when unknown).
- Never read or print external Agent credential/auth files.
- Never overwrite files blocked by Helm path guard without explicit user approval.
"#,
    },
    BuiltinSkillDef {
        id: "helm-view-builder",
        title: "Helm 自定义工作面构建器",
        summary: "引导 Agent 把用户需求转为合法声明式 CustomViewSpec 与可选风格提案，安全持久化并热刷新呈现。",
        content: r#"---
name: helm-view-builder
description: "Build persistent, refreshable declarative Custom Views (`CustomViewSpec`) and optional `StyleProfile` proposals inside Helm without raw scripts or unsafe CSS."
---

# Helm Custom View Builder

Use this skill when the user wants a custom dashboard, monitor card, checklist view, or project-specific workspace surface inside Helm.

## 1. Inspect Native Schema & Tokens
- Read MCP resources `helm://schema/custom-surface` and `helm://style/native-tokens` before designing a view.
- Every view MUST be pure declarative JSON (`CustomViewSpec`) rendered by Helm native Kit components — zero raw HTML, zero arbitrary shell execution, zero raw CSS injection.

## 2. Choose Whitelisted Built-In Data Sources
Bind live data only from Helm's safe built-in read-only providers:
- `projects_summary` — registered projects & active worktree counts
- `git_worktrees` — current branch, dirty counts, ahead/behind
- `governance_status` — active contract, violations, recent check runs
- `workspace_items` — decisions, plans, todos, findings
- `context_health` — recent sessions, context occupancy & cache drop alerts
- `recent_sessions` — latest multi-agent sessions
- `quota_summary` — provider quota windows (read-only)
- `usage_window` — recent token & cost totals
- `lessons` — project pitfalls & prevention rules
- `perf_evidence` — before/after frontend & backend performance anti-bluff evidence cards

## 3. Compose Clean Native Blocks
Use only supported block types (`metrics`, `kv`, `list`, `steps`, `swatches`, `comparison`, `markdown`, `progress_list`, `callout`, `actions`) and whitelisted intents (`copy_text`, `open_file`, `navigate_page`, `resolve_item`, `dismiss_item`, `run_governance_tier`, `open_storage_cleanup`, `open_style_panel`, `refresh_view`, `build_handoff`, `add_lesson`, `open_agent_terminal`).

## 4. Persist & Let the User Confirm
- Save via MCP `helm_view_upsert` or `helm --cli view save --stdin`.
- Respect refresh budget: `refresh.mode` in `manual | on_focus | interval`, with `intervalSec >= 30` (Helm automatically pauses polling when unfocused).
- Agent-created views default to `pendingConfirm: true` so the user can keep, pin, or dismiss them inside Helm.
"#,
    },
    BuiltinSkillDef {
        id: "helm-handoff",
        title: "Helm 上下文健康检查与无损交接",
        summary: "在上下文占用偏高、缓存击穿、压缩或切换 Agent/模型前，查健康度并生成高信噪比交接包。",
        content: r#"---
name: helm-handoff
description: "Inspect session context window health and build compact, high-signal cross-agent handoff bundles before compacting, switching models, or handing work to another coding Agent."
---

# Helm Context Health & Lossless Handoff

Use this skill when a conversation feels slow/bloated, cache hit rate drops sharply, or the user wants to switch models/Agents cleanly without losing task state.

## 1. Check Context Health First
- Run `helm --cli context inspect --cwd "<repo>"` or call MCP `helm_context_inspect` (or read Helm's context health summary).
- Pay attention to:
  - `level`: `healthy` (<55%) | `watch` (55-75%) | `compact_soon` (75-88%) | `critical` (>=88% or cache drop) | `unknown` (never guess unknown window limits).
  - `cacheDropAlert`: sudden drop in prompt cache reuse (e.g. >=70% down to <25%).
- When diagnosing bloat on a specific session, pass `--session <session_key>` to inspect the 5-category breakdown and top 3 heaviest turns.

## 2. Generate a High-Signal Handoff Bundle
- Call MCP `helm_handoff_build` or run:
  `helm --cli handoff build --cwd "<repo>" --format md`
- Optionally pass `--session <session_key>` and `--target-agent <claude|codex|opencode|gemini|antigravity>` and `--write` (writes `<project>/.helm/latest-handoff.md` only when explicitly requested).
- The bundle aggregates authoritative Helm state without dumping raw chat transcripts:
  1. Task contract & acceptance progress
  2. Approved & pending human decisions + style consensus
  3. Active plans, open todos, and verified findings
  4. Live Git branch & dirty file summary
  5. Matching project lessons / pitfalls
  6. Compact source session takeaway (strictly <=1500 chars)

## 3. Clean Transition
- Before handing off, update any completed plan steps or newly discovered pitfalls in Helm so the generated bundle reflects ground truth.
"#,
    },
    BuiltinSkillDef {
        id: "helm-alchemy",
        title: "Helm 经验炼丹与复盘提炼",
        summary: "从项目历史会话、审查记录与修改模式中提炼可复用错题本、剧本或自定义工作面。",
        content: r#"---
name: helm-alchemy
description: "Distill recurring pitfalls, review findings, and successful engineering workflows from Helm project history into reusable Project Lessons, Playbooks, or Custom Views."
---

# Helm Experience Alchemy

Use this skill after finishing a milestone, fixing a tricky regression, or reviewing recent project sessions to turn ad-hoc fixes into durable project guardrails.

## 1. Gather Ground Truth Signals
- Read project context: `helm --cli project context --cwd "<repo>"`
- Check review, workspace & performance history:
  - `helm --cli review status --cwd "<repo>"`
  - `helm --cli workspace query --cwd "<repo>" --include-closed`
  - `helm --cli perf list --cwd "<repo>"`
  - `helm --cli lesson list --cwd "<repo>"`

## 2. Distill Only High-Leverage Rules
Avoid noisy or generic advice. Distill a rule only when it satisfies all three criteria:
1. **Concrete symptom**: rooted in an actual failure, visual defect, or repeated friction in this repository.
2. **Actionable prevention**: states what to do or check next time in 1-2 crisp sentences.
3. **Scoped trigger**: attaches relevant `category` (`ui | motion | backend | context | workflow`) and `triggerPaths[]` so Helm auto-injects it when matching files are touched.

## 3. Persist the Output
- Record prevention rules via `helm_lesson_add`, promote an existing visual/review Finding directly via `helm_finding_promote_lesson` (`helm --cli compare promote-lesson --id <finding_id>`), or run `helm --cli lesson add --stdin`.
- If recurring UI/motion defects keep sneaking in, tighten the project's Visual Redline Hard Gate via `helm_visual_gate_set` (`helm --cli visual-gate set --mode blocking --stop-hook true --auto-lesson true`).
- If a recurring check or visibility gap deserves a permanent dashboard widget, use `helm-view-builder` to propose a declarative `CustomViewSpec`.
- Deduplicate against existing lessons before adding; prefer tightening an existing rule over duplicating it.
"#,
    },
];

pub fn validate_helm_skill_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("helm-")
        || trimmed.len() <= "helm-".len()
        || trimmed.len() > 48
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err("SKILL_ID_INVALID".to_owned());
    }
    Ok(trimmed.to_owned())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn builtin_skills() -> Vec<BuiltinSkillEntry> {
    BUILTIN_SKILL_DEFS
        .iter()
        .map(|def| BuiltinSkillEntry {
            id: def.id.to_owned(),
            title: def.title.to_owned(),
            summary: def.summary.to_owned(),
            mcp_uri: format!("helm://skills/{}", def.id),
            sha256: sha256_hex(def.content.as_bytes()),
            content: def.content.to_owned(),
        })
        .collect()
}

pub fn get_builtin_skill(id: &str) -> Option<BuiltinSkillEntry> {
    let safe = validate_helm_skill_id(id).ok()?;
    builtin_skills().into_iter().find(|s| s.id == safe)
}

fn manifest_path(usage_dir: &Path) -> PathBuf {
    usage_dir.join("mesh").join("skills-sync-manifest.json")
}

fn normalize_manifest_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    {
        raw.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        raw
    }
}

fn load_manifest_locked(usage_dir: &Path) -> SkillsSyncManifest {
    read_json_bounded(&manifest_path(usage_dir), MAX_MESH_JSON_BYTES, true)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn save_manifest_locked(usage_dir: &Path, manifest: &SkillsSyncManifest) -> Result<(), String> {
    let mut copy = manifest.clone();
    copy.version = 1;
    write_json_atomic(&manifest_path(usage_dir), &copy)
}

fn backup_modified_skill(usage_dir: &Path, skill_id: &str, src: &Path) -> Result<String, String> {
    let bytes = fs::read(src).map_err(|_| "SKILL_BACKUP_READ_FAILED".to_owned())?;
    let ts = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let backup = usage_dir
        .join("mesh")
        .join("config-backups")
        .join(format!("skill-{skill_id}-{ts}.SKILL.md"));
    write_bytes_atomic(&backup, &bytes)?;
    Ok(display_path(&backup))
}

fn reject_symlink_chain(root: &Path, skill_dir: &Path, file_path: &Path) -> Result<(), String> {
    for candidate in [root, skill_dir, file_path] {
        if let Ok(meta) = fs::symlink_metadata(candidate) {
            if meta.file_type().is_symlink() {
                return Err("SKILL_SYMLINK_REJECTED".to_owned());
            }
        }
    }
    Ok(())
}

fn inspect_file_status(
    file_path: &Path,
    builtin_sha: &str,
    manifest: &SkillsSyncManifest,
) -> SkillFileStatus {
    let meta = match fs::symlink_metadata(file_path) {
        Ok(m) => m,
        Err(_) => return SkillFileStatus::Missing,
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return SkillFileStatus::ModifiedLocally;
    }
    let Ok(bytes) = fs::read(file_path) else {
        return SkillFileStatus::ModifiedLocally;
    };
    let current_sha = sha256_hex(&bytes);
    if current_sha == builtin_sha {
        return SkillFileStatus::Synced;
    }
    let key = normalize_manifest_key(file_path);
    if manifest
        .files
        .get(&key)
        .is_some_and(|recorded| recorded == &current_sha)
    {
        return SkillFileStatus::Outdated;
    }
    SkillFileStatus::ModifiedLocally
}

struct AgentSkillRootSpec {
    agent_id: &'static str,
    label: &'static str,
    shared_namespace: bool,
    dir: PathBuf,
}

fn resolve_agent_skill_root(agent_id: &str, env: &ResolveEnv) -> Option<AgentSkillRootSpec> {
    let home = env.home.as_ref()?;
    match agent_id {
        "antigravity" => Some(AgentSkillRootSpec {
            agent_id: "antigravity",
            label: "Antigravity",
            shared_namespace: true,
            dir: home.join(".agents").join("skills"),
        }),
        "codex" => Some(AgentSkillRootSpec {
            agent_id: "codex",
            label: "Codex",
            shared_namespace: true,
            dir: home.join(".agents").join("skills"),
        }),
        "claude" => Some(AgentSkillRootSpec {
            agent_id: "claude",
            label: "Claude Code",
            shared_namespace: false,
            dir: home.join(".claude").join("skills"),
        }),
        "cursor" => Some(AgentSkillRootSpec {
            agent_id: "cursor",
            label: "Cursor",
            shared_namespace: false,
            dir: home.join(".cursor").join("skills"),
        }),
        "opencode" => Some(AgentSkillRootSpec {
            agent_id: "opencode",
            label: "OpenCode",
            shared_namespace: false,
            dir: home.join(".config").join("opencode").join("skills"),
        }),
        "gemini" => Some(AgentSkillRootSpec {
            agent_id: "gemini",
            label: "Gemini CLI",
            shared_namespace: false,
            dir: home.join(".gemini").join("skills"),
        }),
        "qoder" => {
            let cn_root = home.join(".qoder-cn");
            let dir = if cn_root.is_dir() {
                cn_root.join("skills")
            } else {
                home.join(".qoder").join("skills")
            };
            Some(AgentSkillRootSpec {
                agent_id: "qoder",
                label: "Qoder",
                shared_namespace: false,
                dir,
            })
        }
        "copilot" => Some(AgentSkillRootSpec {
            agent_id: "copilot",
            label: "GitHub Copilot",
            shared_namespace: false,
            dir: home.join(".copilot").join("skills"),
        }),
        "mimo" => Some(AgentSkillRootSpec {
            agent_id: "mimo",
            label: "MiMo Code",
            shared_namespace: false,
            dir: home.join(".config").join("mimocode").join("skills"),
        }),
        "zcode" => Some(AgentSkillRootSpec {
            agent_id: "zcode",
            label: "ZCode",
            shared_namespace: false,
            dir: home.join(".zcode").join("skills"),
        }),
        "qwen" => Some(AgentSkillRootSpec {
            agent_id: "qwen",
            label: "Qwen Code",
            shared_namespace: false,
            dir: home.join(".qwen").join("skills"),
        }),
        "continue" => Some(AgentSkillRootSpec {
            agent_id: "continue",
            label: "Continue",
            shared_namespace: false,
            dir: home.join(".continue").join("skills"),
        }),
        "workbuddy" => Some(AgentSkillRootSpec {
            agent_id: "workbuddy",
            label: "WorkBuddy",
            shared_namespace: false,
            dir: home.join(".workbuddy").join("skills"),
        }),
        _ => None,
    }
}

fn collect_skill_targets_from_statuses(
    env: &ResolveEnv,
    statuses: &[crate::mcp_adapters::AgentMcpStatus],
) -> Vec<(String, String, Vec<String>, PathBuf, bool, bool)> {
    let mut detected_map: HashMap<String, bool> = HashMap::new();
    for s in statuses {
        detected_map.insert(s.agent.clone(), s.installed || s.mcp_connected);
    }

    let order = [
        "antigravity",
        "codex",
        "claude",
        "cursor",
        "opencode",
        "gemini",
        "qoder",
        "copilot",
        "mimo",
        "zcode",
        "qwen",
        "continue",
        "workbuddy",
    ];

    struct Group {
        target_id: String,
        labels: Vec<String>,
        agent_ids: Vec<String>,
        dir: PathBuf,
        detected: bool,
        shared_namespace: bool,
    }

    let mut groups: Vec<Group> = Vec::new();
    let mut key_to_idx: HashMap<String, usize> = HashMap::new();

    for id in order {
        let Some(spec) = resolve_agent_skill_root(id, env) else {
            continue;
        };
        let is_detected = detected_map.get(id).copied().unwrap_or(false);
        let dedup_key = normalize_manifest_key(&spec.dir);
        if let Some(&idx) = key_to_idx.get(&dedup_key) {
            let g = &mut groups[idx];
            g.labels.push(spec.label.to_owned());
            g.agent_ids.push(spec.agent_id.to_owned());
            g.detected |= is_detected;
            g.shared_namespace = true;
        } else {
            let idx = groups.len();
            let target_id = if spec.shared_namespace {
                "shared-agents".to_owned()
            } else {
                spec.agent_id.to_owned()
            };
            key_to_idx.insert(dedup_key, idx);
            groups.push(Group {
                target_id,
                labels: vec![spec.label.to_owned()],
                agent_ids: vec![spec.agent_id.to_owned()],
                dir: spec.dir,
                detected: is_detected,
                shared_namespace: spec.shared_namespace,
            });
        }
    }

    groups
        .into_iter()
        .map(|g| {
            let label = if g.labels.len() > 1 {
                format!("{}（共享目录）", g.labels.join(" · "))
            } else {
                g.labels.into_iter().next().unwrap_or_else(|| g.target_id.clone())
            };
            (
                g.target_id,
                label,
                g.agent_ids,
                g.dir,
                g.detected,
                g.shared_namespace,
            )
        })
        .collect()
}

pub fn inspect_skill_sync_targets_with_env(
    usage_dir: &Path,
    env: &ResolveEnv,
) -> Vec<SkillSyncTarget> {
    let statuses = inspect_agent_mcp_statuses_with_env(usage_dir, env);
    inspect_skill_sync_targets_with_agents(usage_dir, env, &statuses)
}

pub fn inspect_skill_sync_targets_with_agents(
    usage_dir: &Path,
    env: &ResolveEnv,
    statuses: &[crate::mcp_adapters::AgentMcpStatus],
) -> Vec<SkillSyncTarget> {
    let manifest = load_manifest_locked(usage_dir);
    let skills = builtin_skills();
    let groups = collect_skill_targets_from_statuses(env, statuses);

    groups
        .into_iter()
        .map(
            |(target_id, label, agent_ids, dir, detected, shared_namespace)| {
                let mut synced_count = 0usize;
                let mut outdated_count = 0usize;
                let mut missing_count = 0usize;
                let mut modified_count = 0usize;
                let mut states = Vec::with_capacity(skills.len());

                for skill in &skills {
                    let file_path = dir.join(&skill.id).join("SKILL.md");
                    let status = inspect_file_status(&file_path, &skill.sha256, &manifest);
                    match status {
                        SkillFileStatus::Synced => synced_count += 1,
                        SkillFileStatus::Outdated => outdated_count += 1,
                        SkillFileStatus::Missing => missing_count += 1,
                        SkillFileStatus::ModifiedLocally => modified_count += 1,
                    }
                    states.push(SkillTargetFileState {
                        id: skill.id.clone(),
                        title: skill.title.clone(),
                        status,
                        path: display_path(&file_path),
                    });
                }

                SkillSyncTarget {
                    target_id,
                    label,
                    agent_ids,
                    skills_dir: display_path(&dir),
                    detected,
                    shared_namespace,
                    synced_count,
                    outdated_count,
                    missing_count,
                    modified_count,
                    skills: states,
                }
            },
        )
        .collect()
}

/// Safely exports all built-in `helm-*` skills into `target_dir`.
/// Strictly writes only `<target_dir>/helm-*/SKILL.md`, refuses symlinks, and never overwrites
/// user-modified files unless `force_overwrite` is true (with automatic backup before overwrite).
pub fn export_skills_to_dir(
    usage_dir: &Path,
    target_id: &str,
    target_dir: &Path,
    force_overwrite: bool,
) -> Result<SkillSyncReport, String> {
    if target_dir.as_os_str().is_empty() {
        return Err("SKILL_TARGET_DIR_EMPTY".to_owned());
    }
    if let Ok(meta) = fs::symlink_metadata(target_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("SKILL_TARGET_DIR_INVALID".to_owned());
        }
    }

    let skills = builtin_skills();
    let lock_target = manifest_path(usage_dir);

    with_file_lock(&lock_target, || {
        let mut manifest = load_manifest_locked(usage_dir);
        let mut report = SkillSyncReport {
            target_id: target_id.to_owned(),
            skills_dir: display_path(target_dir),
            written: Vec::new(),
            unchanged: Vec::new(),
            skipped_modified: Vec::new(),
            backups: Vec::new(),
            errors: Vec::new(),
        };
        let mut manifest_dirty = false;

        for skill in &skills {
            let safe_id = match validate_helm_skill_id(&skill.id) {
                Ok(id) => id,
                Err(err) => {
                    report.errors.push(format!("{}: {err}", skill.id));
                    continue;
                }
            };
            let skill_dir = target_dir.join(&safe_id);
            let file_path = skill_dir.join("SKILL.md");

            if let Err(err) = reject_symlink_chain(target_dir, &skill_dir, &file_path) {
                report.errors.push(format!("{safe_id}: {err}"));
                continue;
            }

            let status = inspect_file_status(&file_path, &skill.sha256, &manifest);
            match status {
                SkillFileStatus::Synced => {
                    let key = normalize_manifest_key(&file_path);
                    if manifest.files.get(&key) != Some(&skill.sha256) {
                        manifest.files.insert(key, skill.sha256.clone());
                        manifest_dirty = true;
                    }
                    report.unchanged.push(safe_id);
                }
                SkillFileStatus::ModifiedLocally if !force_overwrite => {
                    report.skipped_modified.push(safe_id);
                }
                SkillFileStatus::Missing
                | SkillFileStatus::Outdated
                | SkillFileStatus::ModifiedLocally => {
                    if status == SkillFileStatus::ModifiedLocally && file_path.is_file() {
                        match backup_modified_skill(usage_dir, &safe_id, &file_path) {
                            Ok(bak) => report.backups.push(bak),
                            Err(err) => {
                                report.errors.push(format!("{safe_id}: {err}"));
                                continue;
                            }
                        }
                    }
                    match write_bytes_atomic(&file_path, skill.content.as_bytes()) {
                        Ok(()) => {
                            let key = normalize_manifest_key(&file_path);
                            manifest.files.insert(key, skill.sha256.clone());
                            manifest_dirty = true;
                            report.written.push(safe_id);
                        }
                        Err(err) => {
                            report.errors.push(format!("{safe_id}: {err}"));
                        }
                    }
                }
            }
        }

        if manifest_dirty {
            save_manifest_locked(usage_dir, &manifest)?;
        }
        Ok(report)
    })
}

pub fn sync_skills_to_target_with_env(
    usage_dir: &Path,
    env: &ResolveEnv,
    target_id: &str,
    force_overwrite: bool,
) -> Result<SkillSyncReport, String> {
    let statuses = inspect_agent_mcp_statuses_with_env(usage_dir, env);
    let groups = collect_skill_targets_from_statuses(env, &statuses);
    let wanted = target_id.trim().to_ascii_lowercase();
    let found = groups.into_iter().find(|(tid, _, agent_ids, _, _, _)| {
        tid.eq_ignore_ascii_case(&wanted)
            || agent_ids.iter().any(|a| a.eq_ignore_ascii_case(&wanted))
    });
    let Some((resolved_id, _, _, dir, _, _)) = found else {
        return Err(format!("SKILL_TARGET_NOT_FOUND:{target_id}"));
    };
    export_skills_to_dir(usage_dir, &resolved_id, &dir, force_overwrite)
}

fn shim_content_for(binary_path: &str) -> String {
    let win_exe = binary_path.replace('/', "\\");
    format!("@echo off\r\n\"{win_exe}\" --cli %*\r\n")
}

pub fn inspect_cli_shim(binary_path: &str, local_app_data: Option<&Path>) -> CliShimStatus {
    let bin_dir = local_app_data
        .map(|d| d.join("Helm").join("bin"))
        .unwrap_or_else(|| PathBuf::from("Helm").join("bin"));
    let shim_path = bin_dir.join("helm.cmd");
    let expected = shim_content_for(binary_path);
    let installed_bytes = fs::read_to_string(&shim_path).ok();
    let installed = installed_bytes.is_some();
    let up_to_date = installed_bytes.as_deref() == Some(expected.as_str());
    CliShimStatus {
        installed,
        up_to_date,
        shim_path: display_path(&shim_path),
        bin_dir: display_path(&bin_dir),
        binary_path: binary_path.to_owned(),
        direct_command: format!("\"{binary_path}\" --cli status"),
    }
}

pub fn install_cli_shim(
    binary_path: &str,
    local_app_data: Option<&Path>,
) -> Result<CliShimStatus, String> {
    let Some(base) = local_app_data else {
        return Err("LOCALAPPDATA_UNAVAILABLE".to_owned());
    };
    let helm_dir = base.join("Helm");
    let bin_dir = helm_dir.join("bin");
    let shim_path = bin_dir.join("helm.cmd");
    for candidate in [&helm_dir, &bin_dir, &shim_path] {
        if let Ok(meta) = fs::symlink_metadata(candidate) {
            if meta.file_type().is_symlink() {
                return Err("CLI_SHIM_SYMLINK_REJECTED".to_owned());
            }
        }
    }
    let content = shim_content_for(binary_path);
    write_bytes_atomic(&shim_path, content.as_bytes())?;
    Ok(inspect_cli_shim(binary_path, Some(base)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn make_env(root: &Path) -> ResolveEnv {
        ResolveEnv {
            home: Some(root.join("home")),
            appdata: Some(root.join("appdata")),
            local_appdata: Some(root.join("localappdata")),
            project_root: Some(root.join("project")),
            exe: "E:/Apps/Helm/helm.exe".to_owned(),
            env_overrides: BTreeMap::new(),
            check_path_bins: false,
        }
    }

    #[test]
    fn builtin_skills_have_valid_helm_names_and_frontmatter() {
        let skills = builtin_skills();
        assert_eq!(skills.len(), 4);
        for s in &skills {
            assert!(validate_helm_skill_id(&s.id).is_ok());
            assert!(s.content.starts_with("---\n"));
            assert!(s.content.contains(&format!("name: {}\n", s.id)));
            assert!(s.content.contains("description: \""));
            assert_eq!(s.sha256.len(), 64);
        }
        assert!(validate_helm_skill_id("other-skill").is_err());
        assert!(validate_helm_skill_id("helm-../escape").is_err());
    }

    #[test]
    fn export_and_sync_protect_non_helm_skills_and_local_edits() {
        let tmp = tempdir().unwrap();
        let usage = tmp.path().join("usage");
        let env = make_env(tmp.path());
        fs::create_dir_all(&usage).unwrap();

        // Pre-populate a non-helm skill in the shared `~/.agents/skills` directory.
        let shared = env.home.as_ref().unwrap().join(".agents").join("skills");
        let third_party = shared.join("apple-design").join("SKILL.md");
        fs::create_dir_all(third_party.parent().unwrap()).unwrap();
        fs::write(&third_party, "custom third-party skill").unwrap();

        // First sync writes all 4 helm-* skills.
        let r1 = sync_skills_to_target_with_env(&usage, &env, "shared-agents", false).unwrap();
        assert_eq!(r1.written.len(), 4);
        assert!(r1.skipped_modified.is_empty());
        assert!(r1.errors.is_empty());
        assert_eq!(
            fs::read_to_string(&third_party).unwrap(),
            "custom third-party skill"
        );

        // Second sync is idempotent.
        let r2 = sync_skills_to_target_with_env(&usage, &env, "antigravity", false).unwrap();
        assert!(r2.written.is_empty());
        assert_eq!(r2.unchanged.len(), 4);

        // Simulate user editing `helm-workspace/SKILL.md` manually.
        let edited_path = shared.join("helm-workspace").join("SKILL.md");
        fs::write(&edited_path, "---\nname: helm-workspace\ndescription: \"mine\"\n---\nCustom\n")
            .unwrap();

        let targets = inspect_skill_sync_targets_with_env(&usage, &env);
        let shared_target = targets
            .iter()
            .find(|t| t.target_id == "shared-agents")
            .unwrap();
        assert_eq!(shared_target.synced_count, 3);
        assert_eq!(shared_target.modified_count, 1);

        // Sync without force must NOT overwrite user edit.
        let r3 = sync_skills_to_target_with_env(&usage, &env, "shared-agents", false).unwrap();
        assert_eq!(r3.skipped_modified, vec!["helm-workspace".to_owned()]);
        assert!(fs::read_to_string(&edited_path).unwrap().contains("Custom"));

        // Sync with force_overwrite backs up and restores official skill.
        let r4 = sync_skills_to_target_with_env(&usage, &env, "shared-agents", true).unwrap();
        assert_eq!(r4.written, vec!["helm-workspace".to_owned()]);
        assert_eq!(r4.backups.len(), 1);
        assert!(Path::new(&r4.backups[0]).is_file());
        assert_eq!(
            fs::read_to_string(&third_party).unwrap(),
            "custom third-party skill"
        );
    }

    #[test]
    fn cli_shim_install_writes_wrapper_without_touching_path() {
        let tmp = tempdir().unwrap();
        let local = tmp.path().join("local");
        let before = inspect_cli_shim("E:/Helm/helm.exe", Some(&local));
        assert!(!before.installed);

        let after = install_cli_shim("E:/Helm/helm.exe", Some(&local)).unwrap();
        assert!(after.installed);
        assert!(after.up_to_date);
        let body = fs::read_to_string(local.join("Helm").join("bin").join("helm.cmd")).unwrap();
        assert!(body.contains("E:\\Helm\\helm.exe\" --cli %*"));
    }
}
