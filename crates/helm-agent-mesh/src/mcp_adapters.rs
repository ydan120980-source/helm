//! Data-driven, non-hardcoded MCP & runtime-hook adapter engine for all Helm-tracked AI Agents.
//!
//! Design invariants:
//! - Built-in adapter rules live in declarative JSON (`default_mcp_adapters.json`), not ad-hoc match chains.
//! - Users and Agents can override any adapter's config path or register custom MCP tools in
//!   `<usage_dir>/mesh/mcp-adapters.json` without modifying Helm binaries.
//! - Every config mutation acquires a per-file OS lock, backs up the target file to
//!   `<usage_dir>/mesh/config-backups/`, preserves JSONC comments, and writes atomically.
//! - Never reads or modifies authentication/token files or `~/.claude.json`.

use crate::jsonc_edit::{
    get_nested_value, has_jsonc_comments, parse_jsonc_object, patch_jsonc_nested_entry,
};
use crate::store_io::{
    read_json_bounded, with_file_lock, write_bytes_atomic, write_json_atomic, MAX_MESH_JSON_BYTES,
};
use project_workspace::display_path;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

const DEFAULT_ADAPTERS_JSON: &str = include_str!("default_mcp_adapters.json");
const CODEX_TOML_BEGIN: &str = "# >>> helm-mcp-start";
const CODEX_TOML_END: &str = "# <<< helm-mcp-end";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigFormat {
    JsonMcpServers,
    JsonMcpServersStdio,
    JsonCopilotLocal,
    JsonMcpLocal,
    JsonNestedMcpServers,
    TomlCodex,
    YamlContinueDropin,
    ManualOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathRuleMode {
    EnvFile,
    EnvDirExistingFile,
    EnvDirFile,
    ExistingFile,
    ExistingGlobSubdir,
    InExistingDir,
    CreateDefault,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookProtocol {
    ClaudeSettings,
    CodexHooks,
    GeminiSettings,
    QoderSettings,
    CursorHooks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpHealth {
    Connected,
    StalePath,
    ShadowConfig,
    Disconnected,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathRule {
    pub mode: PathRuleMode,
    #[serde(default)]
    pub env_var: Option<String>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub required_dir: Option<String>,
    #[serde(default)]
    pub format: Option<ConfigFormat>,
    #[serde(default)]
    pub legacy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookSpec {
    pub scope: String,
    pub protocol: HookProtocol,
    pub path: String,
    pub label: String,
    #[serde(default)]
    pub pre_event: Option<String>,
    #[serde(default)]
    pub pre_matcher: Option<String>,
    #[serde(default)]
    pub pre_arg: Option<String>,
    #[serde(default)]
    pub stop_event: Option<String>,
    #[serde(default)]
    pub stop_arg: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterManifestEntry {
    pub id: String,
    pub label: String,
    pub scope: String,
    pub format: ConfigFormat,
    #[serde(default)]
    pub detect_bins: Vec<String>,
    #[serde(default)]
    pub detect_dirs: Vec<String>,
    #[serde(default)]
    pub detect_files: Vec<String>,
    #[serde(default)]
    pub path_rules: Vec<PathRule>,
    #[serde(default)]
    pub claude_mcpjson_approve: bool,
    #[serde(default)]
    pub hook: Option<HookSpec>,
    #[serde(default)]
    pub manual_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterPathOverride {
    pub config_path: String,
    #[serde(default)]
    pub format: Option<ConfigFormat>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomAgentAdapter {
    pub id: String,
    pub label: String,
    pub config_path: String,
    pub format: ConfigFormat,
    #[serde(default = "default_user_scope")]
    pub scope: String,
}

fn default_user_scope() -> String {
    "user".to_owned()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomMcpAdaptersFile {
    #[serde(default)]
    pub overrides: BTreeMap<String, AdapterPathOverride>,
    #[serde(default)]
    pub custom_agents: Vec<CustomAgentAdapter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMcpStatus {
    pub agent: String,
    pub label: String,
    pub scope: String,
    pub installed: bool,
    pub mcp_connected: bool,
    pub health: McpHealth,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health_detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_config_path: Option<String>,
    pub format: ConfigFormat,
    pub custom_path: bool,
    pub custom_agent: bool,
    pub hook_supported: bool,
    pub hook_connected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook_config_path: Option<String>,
    pub can_auto_connect: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
    pub manual_snippet: String,
    pub note: String,
}

#[derive(Debug, Clone)]
pub struct ResolveEnv {
    pub home: Option<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub local_appdata: Option<PathBuf>,
    pub project_root: Option<PathBuf>,
    pub exe: String,
    pub env_overrides: BTreeMap<String, String>,
    pub check_path_bins: bool,
}

impl ResolveEnv {
    pub fn from_system(project_root: Option<&Path>, exe: String) -> Self {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        let appdata = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        let local_appdata = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        Self {
            home,
            appdata,
            local_appdata,
            project_root: project_root.map(Path::to_path_buf),
            exe,
            env_overrides: BTreeMap::new(),
            check_path_bins: true,
        }
    }

    fn get_env(&self, key: &str) -> Option<String> {
        if let Some(v) = self.env_overrides.get(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
            return None;
        }
        if !self.check_path_bins {
            // In isolated unit tests, never leak ambient host env variables.
            return None;
        }
        std::env::var(key)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    }

    fn expand_template(&self, template: &str) -> Option<PathBuf> {
        let rest = if let Some(r) = template.strip_prefix("$HOME") {
            let base = self.home.as_ref()?;
            return Some(join_rel(base, r));
        } else if let Some(r) = template.strip_prefix("$APPDATA") {
            let base = self.appdata.as_ref()?;
            return Some(join_rel(base, r));
        } else if let Some(r) = template.strip_prefix("$LOCALAPPDATA") {
            let base = self.local_appdata.as_ref()?;
            return Some(join_rel(base, r));
        } else if let Some(r) = template.strip_prefix("$PROJECT") {
            let base = self.project_root.as_ref()?;
            return Some(join_rel(base, r));
        } else {
            template
        };
        let p = PathBuf::from(rest);
        if p.is_absolute() {
            Some(p)
        } else {
            None
        }
    }
}

fn join_rel(base: &Path, suffix: &str) -> PathBuf {
    let trimmed = suffix.trim_start_matches(['/', '\\']);
    if trimmed.is_empty() {
        return base.to_path_buf();
    }
    let mut out = base.to_path_buf();
    for part in trimmed.split(['/', '\\']).filter(|s| !s.is_empty()) {
        out.push(part);
    }
    out
}

pub fn builtin_adapter_manifest() -> Vec<AdapterManifestEntry> {
    serde_json::from_str(DEFAULT_ADAPTERS_JSON).unwrap_or_default()
}

fn custom_adapters_path(usage_dir: &Path) -> PathBuf {
    usage_dir.join("mesh").join("mcp-adapters.json")
}

pub fn load_custom_adapters(usage_dir: &Path) -> CustomMcpAdaptersFile {
    let path = custom_adapters_path(usage_dir);
    read_json_bounded(&path, MAX_MESH_JSON_BYTES, true)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn save_custom_adapters(usage_dir: &Path, cfg: &CustomMcpAdaptersFile) -> Result<(), String> {
    let path = custom_adapters_path(usage_dir);
    with_file_lock(&path, || write_json_atomic(&path, cfg))
        .map_err(|_| "MCP_ADAPTER_CONFIG_SAVE_FAILED".to_owned())
}

pub fn validate_custom_config_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return Err("MCP_CUSTOM_PATH_INVALID".to_owned());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_absolute() {
        return Err("MCP_CUSTOM_PATH_MUST_BE_ABSOLUTE".to_owned());
    }
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err("MCP_CUSTOM_PATH_TRAVERSAL".to_owned());
        }
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .ok_or_else(|| "MCP_CUSTOM_PATH_INVALID".to_owned())?;
    let forbidden_exact = [
        ".claude.json",
        "auth.json",
        "credentials.json",
        ".credentials.yaml",
        ".credentials.yml",
        ".env",
        "secrets.json",
        "tokens.json",
        "oauth.json",
        "keychain.json",
    ];
    if forbidden_exact.contains(&file_name.as_str())
        || file_name.starts_with(".env.")
        || file_name.contains("credential")
        || file_name.contains("secret")
        || file_name.contains("keychain")
        || file_name.contains("token")
    {
        return Err("MCP_CUSTOM_PATH_FORBIDDEN_SENSITIVE".to_owned());
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "json" | "jsonc" | "toml" | "yaml" | "yml") {
        return Err("MCP_CUSTOM_PATH_UNSUPPORTED_EXT".to_owned());
    }
    if path.exists() {
        let meta = fs::symlink_metadata(&path).map_err(|_| "MCP_CUSTOM_PATH_UNREADABLE".to_owned())?;
        if meta.file_type().is_symlink() || meta.is_dir() {
            return Err("MCP_CUSTOM_PATH_SYMLINK_OR_DIR".to_owned());
        }
    }
    Ok(path)
}

fn sanitize_custom_agent_id(raw: &str) -> Result<String, String> {
    let cleaned: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(['-', '_']).to_owned();
    if trimmed.is_empty() || trimmed.len() > 40 {
        return Err("CUSTOM_AGENT_ID_INVALID".to_owned());
    }
    let id = if trimmed.starts_with("custom-") {
        trimmed
    } else {
        format!("custom-{trimmed}")
    };
    Ok(id)
}

pub fn set_agent_config_override(
    usage_dir: &Path,
    agent_id: &str,
    config_path: &str,
    format: Option<ConfigFormat>,
) -> Result<CustomMcpAdaptersFile, String> {
    let validated = validate_custom_config_path(config_path)?;
    let mut cfg = load_custom_adapters(usage_dir);
    let inferred = format.or_else(|| infer_format_from_path(&validated));
    cfg.overrides.insert(
        agent_id.trim().to_ascii_lowercase(),
        AdapterPathOverride {
            config_path: display_path(&validated),
            format: inferred,
        },
    );
    save_custom_adapters(usage_dir, &cfg)?;
    Ok(cfg)
}

pub fn clear_agent_config_override(
    usage_dir: &Path,
    agent_id: &str,
) -> Result<CustomMcpAdaptersFile, String> {
    let mut cfg = load_custom_adapters(usage_dir);
    cfg.overrides.remove(&agent_id.trim().to_ascii_lowercase());
    save_custom_adapters(usage_dir, &cfg)?;
    Ok(cfg)
}

pub fn upsert_custom_agent_adapter(
    usage_dir: &Path,
    id_or_label: &str,
    label: &str,
    config_path: &str,
    format: ConfigFormat,
) -> Result<CustomMcpAdaptersFile, String> {
    let validated = validate_custom_config_path(config_path)?;
    let clean_label = label.trim();
    if clean_label.is_empty() || clean_label.len() > 64 {
        return Err("CUSTOM_AGENT_LABEL_INVALID".to_owned());
    }
    if format == ConfigFormat::ManualOnly {
        return Err("CUSTOM_AGENT_FORMAT_INVALID".to_owned());
    }
    let id = sanitize_custom_agent_id(if id_or_label.trim().is_empty() {
        clean_label
    } else {
        id_or_label
    })?;
    let mut cfg = load_custom_adapters(usage_dir);
    let entry = CustomAgentAdapter {
        id: id.clone(),
        label: clean_label.to_owned(),
        config_path: display_path(&validated),
        format,
        scope: "user".to_owned(),
    };
    if let Some(slot) = cfg.custom_agents.iter_mut().find(|a| a.id == id) {
        *slot = entry;
    } else {
        if cfg.custom_agents.len() >= 32 {
            return Err("CUSTOM_AGENT_LIMIT_REACHED".to_owned());
        }
        cfg.custom_agents.push(entry);
    }
    save_custom_adapters(usage_dir, &cfg)?;
    Ok(cfg)
}

pub fn remove_custom_agent_adapter(
    usage_dir: &Path,
    agent_id: &str,
) -> Result<CustomMcpAdaptersFile, String> {
    let mut cfg = load_custom_adapters(usage_dir);
    let target = agent_id.trim().to_ascii_lowercase();
    cfg.custom_agents.retain(|a| a.id != target);
    cfg.overrides.remove(&target);
    save_custom_adapters(usage_dir, &cfg)?;
    Ok(cfg)
}

fn infer_format_from_path(path: &Path) -> Option<ConfigFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "toml" => Some(ConfigFormat::TomlCodex),
        "yaml" | "yml" => Some(ConfigFormat::YamlContinueDropin),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct ResolvedCandidate {
    path: PathBuf,
    format: ConfigFormat,
    legacy: bool,
}

#[derive(Debug, Clone)]
struct ResolvedAdapter {
    entry: AdapterManifestEntry,
    primary: Option<ResolvedCandidate>,
    all_candidates: Vec<ResolvedCandidate>,
    custom_path: bool,
    custom_agent: bool,
}

fn path_dedup_key(path: &Path) -> String {
    let s = display_path(path).replace('\\', "/");
    #[cfg(windows)]
    {
        s.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        s
    }
}

fn resolve_candidates_for_entry(
    entry: &AdapterManifestEntry,
    override_cfg: Option<&AdapterPathOverride>,
    env: &ResolveEnv,
) -> (Option<ResolvedCandidate>, Vec<ResolvedCandidate>, bool) {
    let mut primary: Option<ResolvedCandidate> = None;
    let mut all = Vec::new();
    let mut seen = HashSet::new();
    let mut custom_path = false;

    if let Some(ov) = override_cfg {
        if let Ok(p) = validate_custom_config_path(&ov.config_path) {
            let fmt = ov.format.unwrap_or_else(|| {
                if entry.format == ConfigFormat::ManualOnly {
                    ConfigFormat::JsonMcpServers
                } else {
                    entry.format
                }
            });
            let cand = ResolvedCandidate {
                path: p,
                format: fmt,
                legacy: false,
            };
            seen.insert(path_dedup_key(&cand.path));
            primary = Some(cand.clone());
            all.push(cand);
            custom_path = true;
        }
    }

    for rule in &entry.path_rules {
        let fmt = rule.format.unwrap_or(entry.format);
        let maybe_path: Option<(PathBuf, bool)> = match rule.mode {
            PathRuleMode::EnvFile => rule
                .env_var
                .as_deref()
                .and_then(|v| env.get_env(v))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| (p, true)),
            PathRuleMode::EnvDirExistingFile => rule
                .env_var
                .as_deref()
                .and_then(|v| env.get_env(v))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|dir| {
                    let p = join_rel(&dir, &rule.path);
                    let active = p.is_file();
                    (p, active)
                }),
            PathRuleMode::EnvDirFile => rule
                .env_var
                .as_deref()
                .and_then(|v| env.get_env(v))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|dir| (join_rel(&dir, &rule.path), true)),
            PathRuleMode::ExistingFile => env.expand_template(&rule.path).map(|p| {
                let active = p.is_file();
                (p, active)
            }),
            PathRuleMode::ExistingGlobSubdir => {
                rule.path.split_once("/*/").and_then(|(prefix, suffix)| {
                    let parent = env.expand_template(prefix)?;
                    let entries = fs::read_dir(&parent).ok()?;
                    let mut best: Option<(PathBuf, u128, u64)> = None;
                    for entry in entries.flatten() {
                        let Ok(dir_meta) = fs::symlink_metadata(entry.path()) else {
                            continue;
                        };
                        if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
                            continue;
                        }
                        let candidate = join_rel(&entry.path(), suffix);
                        let Ok(meta) = fs::symlink_metadata(&candidate) else {
                            continue;
                        };
                        if meta.file_type().is_symlink() || !meta.is_file() {
                            continue;
                        }
                        let mtime = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_millis())
                            .unwrap_or(0);
                        let len = meta.len();
                        let better = match &best {
                            None => true,
                            Some((_, bm, bl)) => (len > 0 && *bl == 0) || (mtime, len) > (*bm, *bl),
                        };
                        if better {
                            best = Some((candidate, mtime, len));
                        }
                    }
                    best.map(|(p, _, _)| (p, true))
                })
            }
            PathRuleMode::InExistingDir => {
                let dir_ok = rule
                    .required_dir
                    .as_deref()
                    .and_then(|d| env.expand_template(d))
                    .is_some_and(|d| d.is_dir());
                env.expand_template(&rule.path).map(|p| (p, dir_ok))
            }
            PathRuleMode::CreateDefault => env.expand_template(&rule.path).map(|p| (p, true)),
        };

        let Some((path, matched_for_primary)) = maybe_path else {
            continue;
        };
        let key = path_dedup_key(&path);
        let cand = ResolvedCandidate {
            path,
            format: fmt,
            legacy: rule.legacy,
        };
        if primary.is_none() && matched_for_primary {
            primary = Some(cand.clone());
        }
        if seen.insert(key) {
            all.push(cand);
        }
    }

    (primary, all, custom_path)
}

fn load_effective_adapters(usage_dir: &Path, env: &ResolveEnv) -> Vec<ResolvedAdapter> {
    let custom = load_custom_adapters(usage_dir);
    let mut out = Vec::new();
    for entry in builtin_adapter_manifest() {
        let ov = custom.overrides.get(&entry.id);
        let (primary, all_candidates, custom_path) = resolve_candidates_for_entry(&entry, ov, env);
        out.push(ResolvedAdapter {
            entry,
            primary,
            all_candidates,
            custom_path,
            custom_agent: false,
        });
    }
    for custom_agent in custom.custom_agents {
        let Ok(path) = validate_custom_config_path(&custom_agent.config_path) else {
            continue;
        };
        let cand = ResolvedCandidate {
            path,
            format: custom_agent.format,
            legacy: false,
        };
        let entry = AdapterManifestEntry {
            id: custom_agent.id,
            label: custom_agent.label,
            scope: custom_agent.scope,
            format: custom_agent.format,
            detect_bins: Vec::new(),
            detect_dirs: Vec::new(),
            detect_files: Vec::new(),
            path_rules: Vec::new(),
            claude_mcpjson_approve: false,
            hook: None,
            manual_hint: None,
        };
        out.push(ResolvedAdapter {
            entry,
            primary: Some(cand.clone()),
            all_candidates: vec![cand],
            custom_path: true,
            custom_agent: true,
        });
    }
    out
}

fn backup_before_write(usage_dir: &Path, target: &Path) {
    if !target.is_file() {
        return;
    }
    let backup_dir = usage_dir.join("mesh").join("config-backups");
    let _ = fs::create_dir_all(&backup_dir);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0u64, |d| d.as_secs());
    let name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config");
    let dest = backup_dir.join(format!("{ts}-{name}.bak"));
    let _ = fs::copy(target, dest);
}

fn normalize_exe_for_compare(raw: &str) -> String {
    let stripped = raw
        .trim()
        .trim_matches('"')
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    #[cfg(windows)]
    {
        stripped.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        stripped
    }
}

fn commands_match(configured: &str, current_exe: &str) -> bool {
    let a = normalize_exe_for_compare(configured);
    let b = normalize_exe_for_compare(current_exe);
    !a.is_empty() && a == b
}

fn json_container_path(format: ConfigFormat) -> Option<&'static [&'static str]> {
    match format {
        ConfigFormat::JsonMcpServers
        | ConfigFormat::JsonMcpServersStdio
        | ConfigFormat::JsonCopilotLocal => Some(&["mcpServers"]),
        ConfigFormat::JsonMcpLocal => Some(&["mcp"]),
        ConfigFormat::JsonNestedMcpServers => Some(&["mcp", "servers"]),
        ConfigFormat::TomlCodex | ConfigFormat::YamlContinueDropin | ConfigFormat::ManualOnly => {
            None
        }
    }
}

fn build_json_entry(format: ConfigFormat, exe: &str) -> Value {
    match format {
        ConfigFormat::JsonMcpServers | ConfigFormat::JsonNestedMcpServers => json!({
            "command": exe,
            "args": ["--mcp-server"]
        }),
        ConfigFormat::JsonMcpServersStdio => json!({
            "type": "stdio",
            "command": exe,
            "args": ["--mcp-server"]
        }),
        ConfigFormat::JsonCopilotLocal => json!({
            "type": "local",
            "command": exe,
            "args": ["--mcp-server"],
            "tools": ["*"]
        }),
        ConfigFormat::JsonMcpLocal => json!({
            "type": "local",
            "command": [exe, "--mcp-server"],
            "enabled": true
        }),
        _ => json!({
            "command": exe,
            "args": ["--mcp-server"]
        }),
    }
}

fn extract_helm_command_from_file(path: &Path, format: ConfigFormat) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    match format {
        ConfigFormat::TomlCodex => extract_codex_toml_command(&raw),
        ConfigFormat::YamlContinueDropin => extract_continue_yaml_command(&raw),
        ConfigFormat::ManualOnly => None,
        _ => {
            let container = json_container_path(format)?;
            let parsed = parse_jsonc_object(&raw).ok()?;
            let entry = get_nested_value(&parsed, container, "helm")?;
            if let Some(cmd_str) = entry.get("command").and_then(Value::as_str) {
                return Some(cmd_str.to_owned());
            }
            if let Some(arr) = entry.get("command").and_then(Value::as_array) {
                if let Some(first) = arr.first().and_then(Value::as_str) {
                    return Some(first.to_owned());
                }
            }
            // Entry exists even if command shape is non-standard -> mark empty so health reports stale.
            Some(String::new())
        }
    }
}

fn extract_codex_toml_command(raw: &str) -> Option<String> {
    let mut in_helm = false;
    let mut found_section = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == "[mcp_servers.helm]" {
            in_helm = true;
            found_section = true;
            continue;
        }
        if in_helm && trimmed.starts_with('[') && !trimmed.starts_with("[mcp_servers.helm.") {
            in_helm = false;
        }
        if in_helm {
            if let Some(rest) = trimmed.strip_prefix("command") {
                let rest = rest.trim_start();
                if let Some(rhs) = rest.strip_prefix('=') {
                    let val = rhs.trim();
                    if let Ok(s) = serde_json::from_str::<String>(val) {
                        return Some(s);
                    }
                    return Some(val.trim_matches(['"', '\'']).to_owned());
                }
            }
        }
    }
    if found_section {
        Some(String::new())
    } else {
        None
    }
}

fn extract_continue_yaml_command(raw: &str) -> Option<String> {
    if !raw.contains("--mcp-server") && !raw.contains("name: helm") {
        return None;
    }
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("command:") {
            let val = rest.trim();
            if let Ok(s) = serde_json::from_str::<String>(val) {
                return Some(s);
            }
            return Some(val.trim_matches(['"', '\'']).to_owned());
        }
    }
    Some(String::new())
}

fn update_codex_toml_mcp(
    usage_dir: &Path,
    path: &Path,
    exe: &str,
    connect: bool,
) -> Result<(), String> {
    with_file_lock(path, || {
        backup_before_write(usage_dir, path);
        let existing = fs::read_to_string(path).unwrap_or_default();
        let mut cleaned = existing;
        if let (Some(start), Some(end)) = (cleaned.find(CODEX_TOML_BEGIN), cleaned.find(CODEX_TOML_END)) {
            if start < end {
                let after = end + CODEX_TOML_END.len();
                cleaned.replace_range(start..after, "");
            }
        }
        if cleaned.contains("[mcp_servers.helm]") {
            let mut out_lines = Vec::new();
            let mut skipping = false;
            for line in cleaned.lines() {
                let trimmed = line.trim();
                if trimmed == "[mcp_servers.helm]" {
                    skipping = true;
                    continue;
                }
                if skipping && trimmed.starts_with('[') && !trimmed.starts_with("[mcp_servers.helm.") {
                    skipping = false;
                }
                if !skipping {
                    out_lines.push(line);
                }
            }
            cleaned = out_lines.join("\n");
        }
        let trimmed = cleaned.trim_end().to_owned();
        let next = if connect {
            let escaped = exe.replace('\\', "\\\\").replace('"', "\\\"");
            let block = format!(
                "{CODEX_TOML_BEGIN}\n[mcp_servers.helm]\ncommand = \"{escaped}\"\nargs = [\"--mcp-server\"]\n{CODEX_TOML_END}\n"
            );
            if trimmed.is_empty() {
                block
            } else {
                format!("{trimmed}\n\n{block}")
            }
        } else if trimmed.is_empty() {
            String::new()
        } else {
            format!("{trimmed}\n")
        };
        write_bytes_atomic(path, next.as_bytes()).map_err(|_| "MCP_CONFIG_WRITE_FAILED".to_owned())
    })
}

fn update_continue_yaml_mcp(
    usage_dir: &Path,
    path: &Path,
    exe: &str,
    connect: bool,
) -> Result<(), String> {
    with_file_lock(path, || {
        backup_before_write(usage_dir, path);
        if !connect {
            if path.is_file() {
                fs::remove_file(path).map_err(|_| "MCP_CONFIG_WRITE_FAILED".to_owned())?;
            }
            return Ok(());
        }
        let escaped = serde_json::to_string(exe).map_err(|_| "MCP_CONFIG_ENCODE_FAILED".to_owned())?;
        let yaml = format!(
            "name: Helm MCP\nversion: 0.0.1\nschema: v1\nmcpServers:\n  - name: helm\n    command: {escaped}\n    args:\n      - \"--mcp-server\"\n"
        );
        write_bytes_atomic(path, yaml.as_bytes()).map_err(|_| "MCP_CONFIG_WRITE_FAILED".to_owned())
    })
}

fn update_json_or_jsonc_mcp(
    usage_dir: &Path,
    path: &Path,
    format: ConfigFormat,
    exe: &str,
    connect: bool,
) -> Result<(), String> {
    let container = json_container_path(format).ok_or_else(|| "MCP_FORMAT_UNSUPPORTED".to_owned())?;
    with_file_lock(path, || {
        let raw = if path.is_file() {
            fs::read_to_string(path).map_err(|_| "MCP_CONFIG_READ_FAILED".to_owned())?
        } else {
            String::new()
        };
        if !connect && raw.trim().is_empty() {
            return Ok(());
        }
        let entry = build_json_entry(format, exe);
        let patched = patch_jsonc_nested_entry(
            &raw,
            container,
            "helm",
            if connect { Some(&entry) } else { None },
        )?;
        backup_before_write(usage_dir, path);
        write_bytes_atomic(path, patched.as_bytes())
            .map_err(|_| "MCP_CONFIG_WRITE_FAILED".to_owned())
    })
}

fn update_candidate_file(
    usage_dir: &Path,
    cand: &ResolvedCandidate,
    exe: &str,
    connect: bool,
) -> Result<(), String> {
    match cand.format {
        ConfigFormat::TomlCodex => update_codex_toml_mcp(usage_dir, &cand.path, exe, connect),
        ConfigFormat::YamlContinueDropin => {
            update_continue_yaml_mcp(usage_dir, &cand.path, exe, connect)
        }
        ConfigFormat::ManualOnly => Err("MCP_MANUAL_ONLY".to_owned()),
        _ => update_json_or_jsonc_mcp(usage_dir, &cand.path, cand.format, exe, connect),
    }
}

fn sync_claude_mcpjson_approval(
    usage_dir: &Path,
    project_root: &Path,
    connect: bool,
) -> Result<(), String> {
    let settings_path = project_root.join(".claude").join("settings.local.json");
    with_file_lock(&settings_path, || {
        let raw = if settings_path.is_file() {
            fs::read_to_string(&settings_path).map_err(|_| "MCP_CONFIG_READ_FAILED".to_owned())?
        } else {
            if !connect {
                return Ok(());
            }
            String::new()
        };
        let mut root = parse_jsonc_object(&raw)?;
        let obj = root
            .as_object_mut()
            .ok_or_else(|| "MCP_CONFIG_INVALID_JSON".to_owned())?;
        let mut list: Vec<Value> = obj
            .get("enabledMcpjsonServers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        list.retain(|v| v.as_str() != Some("helm"));
        if connect {
            list.push(Value::String("helm".to_owned()));
            obj.insert("enabledMcpjsonServers".to_owned(), Value::Array(list));
        } else if obj.contains_key("enabledMcpjsonServers") {
            obj.insert("enabledMcpjsonServers".to_owned(), Value::Array(list));
        } else {
            return Ok(());
        }
        backup_before_write(usage_dir, &settings_path);
        let rendered = serde_json::to_string_pretty(&root)
            .map_err(|_| "MCP_CONFIG_ENCODE_FAILED".to_owned())?;
        write_bytes_atomic(&settings_path, format!("{rendered}\n").as_bytes())
            .map_err(|_| "MCP_CONFIG_WRITE_FAILED".to_owned())
    })
}

fn hook_command_for_exe(exe: &str, arg: &str) -> String {
    let normalized = exe.replace('\\', "/");
    format!("\"{normalized}\" --hook {arg}")
}

fn is_helm_hook_entry(entry: &Value) -> bool {
    let text = entry.to_string();
    text.contains("--hook ")
        && (text.contains("pre-tool-use")
            || text.contains("before-tool")
            || text.contains("after-file-edit")
            || text.contains("after-agent")
            || text.contains("--hook stop"))
}

fn inspect_hook_connected(spec: &HookSpec, env: &ResolveEnv) -> (bool, Option<PathBuf>) {
    let Some(path) = env.expand_template(&spec.path) else {
        return (false, None);
    };
    if !path.is_file() {
        return (false, Some(path));
    }
    let connected = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| parse_jsonc_object(&raw).ok())
        .and_then(|root| root.get("hooks").cloned())
        .map(|hooks| {
            let pre_ok = spec
                .pre_event
                .as_deref()
                .and_then(|ev| hooks.get(ev))
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(is_helm_hook_entry));
            let stop_ok = spec
                .stop_event
                .as_deref()
                .and_then(|ev| hooks.get(ev))
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(is_helm_hook_entry));
            pre_ok || stop_ok
        })
        .unwrap_or(false);
    (connected, Some(path))
}

pub fn set_agent_hooks_with_env(
    usage_dir: &Path,
    agent: &str,
    env: &ResolveEnv,
    connect: bool,
) -> Result<bool, String> {
    let adapters = load_effective_adapters(usage_dir, env);
    let target = adapters
        .into_iter()
        .find(|a| a.entry.id == agent)
        .ok_or_else(|| "HOOK_AGENT_UNSUPPORTED".to_owned())?;
    let spec = target
        .entry
        .hook
        .ok_or_else(|| "HOOK_AGENT_UNSUPPORTED".to_owned())?;
    let path = env
        .expand_template(&spec.path)
        .ok_or_else(|| "PROJECT_REQUIRED_FOR_HOOK".to_owned())?;

    with_file_lock(&path, || {
        let raw = if path.is_file() {
            fs::read_to_string(&path).map_err(|_| "HOOK_CONFIG_READ_FAILED".to_owned())?
        } else {
            String::new()
        };
        let mut root = parse_jsonc_object(&raw).map_err(|_| "HOOK_CONFIG_INVALID_JSON".to_owned())?;
        let obj = root
            .as_object_mut()
            .ok_or_else(|| "HOOK_CONFIG_INVALID_JSON".to_owned())?;
        if spec.protocol == HookProtocol::CursorHooks && !obj.contains_key("version") {
            obj.insert("version".to_owned(), json!(1));
        }
        let hooks = obj.entry("hooks".to_owned()).or_insert_with(|| json!({}));
        if !hooks.is_object() {
            *hooks = json!({});
        }
        let hooks_map = hooks.as_object_mut().unwrap();

        let mut events: Vec<(&str, Option<&str>, &str)> = Vec::new();
        if let (Some(ev), Some(arg)) = (spec.pre_event.as_deref(), spec.pre_arg.as_deref()) {
            events.push((ev, spec.pre_matcher.as_deref(), arg));
        }
        if let (Some(ev), Some(arg)) = (spec.stop_event.as_deref(), spec.stop_arg.as_deref()) {
            events.push((ev, None, arg));
        }

        for (event, matcher, arg) in events {
            let arr = hooks_map
                .entry(event.to_owned())
                .or_insert_with(|| json!([]));
            if !arr.is_array() {
                *arr = json!([]);
            }
            let list = arr.as_array_mut().unwrap();
            list.retain(|entry| !is_helm_hook_entry(entry));
            if connect {
                let cmd = hook_command_for_exe(&env.exe, arg);
                let entry = match spec.protocol {
                    HookProtocol::CursorHooks => json!({ "command": cmd }),
                    HookProtocol::GeminiSettings => {
                        let handler = json!({
                            "name": format!("helm-{arg}"),
                            "type": "command",
                            "command": cmd,
                            "timeout": 5000
                        });
                        if let Some(m) = matcher {
                            json!({ "matcher": m, "hooks": [handler] })
                        } else {
                            json!({ "hooks": [handler] })
                        }
                    }
                    HookProtocol::ClaudeSettings
                    | HookProtocol::CodexHooks
                    | HookProtocol::QoderSettings => {
                        let handler = json!({ "type": "command", "command": cmd });
                        if let Some(m) = matcher {
                            json!({ "matcher": m, "hooks": [handler] })
                        } else {
                            json!({ "hooks": [handler] })
                        }
                    }
                };
                list.push(entry);
            }
        }

        let rendered = if has_jsonc_comments(&raw) {
            let hooks_val = root.get("hooks").cloned().unwrap_or_else(|| json!({}));
            patch_jsonc_nested_entry(&raw, &[], "hooks", Some(&hooks_val))
                .map_err(|_| "HOOK_CONFIG_ENCODE_FAILED".to_owned())?
        } else {
            let pretty = serde_json::to_string_pretty(&root)
                .map_err(|_| "HOOK_CONFIG_ENCODE_FAILED".to_owned())?;
            format!("{pretty}\n")
        };
        backup_before_write(usage_dir, &path);
        write_bytes_atomic(&path, rendered.as_bytes())
            .map_err(|_| "HOOK_CONFIG_WRITE_FAILED".to_owned())
    })?;
    Ok(connect)
}

fn manual_snippet_for(format: ConfigFormat, exe: &str) -> String {
    match format {
        ConfigFormat::TomlCodex => format!(
            "[mcp_servers.helm]\ncommand = \"{}\"\nargs = [\"--mcp-server\"]",
            exe.replace('\\', "\\\\")
        ),
        ConfigFormat::YamlContinueDropin => {
            let escaped = serde_json::to_string(exe).unwrap_or_else(|_| format!("\"{exe}\""));
            format!(
                "name: Helm MCP\nversion: 0.0.1\nschema: v1\nmcpServers:\n  - name: helm\n    command: {escaped}\n    args:\n      - \"--mcp-server\""
            )
        }
        ConfigFormat::ManualOnly => format!("\"{}\" --mcp-server", exe.replace('\\', "/")),
        _ => {
            let entry = build_json_entry(format, exe);
            let wrapped = match json_container_path(format) {
                Some(["mcpServers"]) => json!({ "mcpServers": { "helm": entry } }),
                Some(["mcp"]) => json!({ "mcp": { "helm": entry } }),
                Some(["mcp", "servers"]) => json!({ "mcp": { "servers": { "helm": entry } } }),
                _ => json!({ "mcpServers": { "helm": entry } }),
            };
            serde_json::to_string_pretty(&wrapped).unwrap_or_default()
        }
    }
}

fn dir_has_agent_footprint(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        // Cross-agent skill installers (e.g. `npx skills add`) materialize `~/.qwen/skills`,
        // `~/.continue/skills`, `~/.qoder/skills` even when the tool itself was never installed.
        if matches!(
            name.as_str(),
            "skills" | "skill" | ".ds_store" | "thumbs.db" | "desktop.ini"
        ) {
            continue;
        }
        return true;
    }
    false
}

fn file_has_agent_footprint(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() == 0 {
        return false;
    }
    if matches!(ext.as_str(), "json" | "jsonc") && meta.len() <= 256 {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(Value::Object(map)) = parse_jsonc_object(&raw) {
                if map.is_empty() {
                    return false;
                }
                let only_empty_mcp_containers = map.iter().all(|(k, v)| {
                    matches!(k.as_str(), "mcpServers" | "mcp")
                        && v.as_object().is_some_and(|inner| {
                            inner.is_empty()
                                || (inner.len() == 1
                                    && inner
                                        .get("servers")
                                        .and_then(Value::as_object)
                                        .is_some_and(|s| s.is_empty()))
                        })
                });
                if only_empty_mcp_containers {
                    return false;
                }
            }
        }
    }
    true
}

fn claude_mcpjson_approved(project_root: &Path) -> bool {
    let settings_path = project_root.join(".claude").join("settings.local.json");
    let Ok(raw) = fs::read_to_string(&settings_path) else {
        return false;
    };
    let Ok(root) = parse_jsonc_object(&raw) else {
        return false;
    };
    if root
        .get("enableAllProjectMcpServers")
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    root.get("enabledMcpjsonServers")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("helm")))
}

fn detect_installed(adapter: &ResolvedAdapter, env: &ResolveEnv) -> bool {
    if adapter.custom_agent {
        return true;
    }
    if env.check_path_bins && !adapter.entry.detect_bins.is_empty() {
        let bin_refs: Vec<&str> = adapter.entry.detect_bins.iter().map(String::as_str).collect();
        if helm_governance::find_executable(&bin_refs, &[]).is_some() {
            return true;
        }
    }
    for d in &adapter.entry.detect_dirs {
        if env.expand_template(d).is_some_and(|p| dir_has_agent_footprint(&p)) {
            return true;
        }
    }
    for f in &adapter.entry.detect_files {
        if env.expand_template(f).is_some_and(|p| file_has_agent_footprint(&p)) {
            return true;
        }
    }
    adapter
        .primary
        .as_ref()
        .is_some_and(|c| file_has_agent_footprint(&c.path))
}

pub fn inspect_agent_mcp_statuses_with_env(
    usage_dir: &Path,
    env: &ResolveEnv,
) -> Vec<AgentMcpStatus> {
    let adapters = load_effective_adapters(usage_dir, env);
    let mut out = Vec::with_capacity(adapters.len());

    for adapter in adapters {
        let installed = detect_installed(&adapter, env);
        let effective_format = adapter
            .primary
            .as_ref()
            .map_or(adapter.entry.format, |p| p.format);
        let config_path = adapter.primary.as_ref().map(|p| display_path(&p.path));

        let primary_cmd = adapter
            .primary
            .as_ref()
            .and_then(|p| extract_helm_command_from_file(&p.path, p.format));

        let primary_key = adapter.primary.as_ref().map(|p| path_dedup_key(&p.path));
        let shadow = adapter.all_candidates.iter().find(|cand| {
            let is_primary = primary_key
                .as_deref()
                .is_some_and(|k| k == path_dedup_key(&cand.path));
            !is_primary && extract_helm_command_from_file(&cand.path, cand.format).is_some()
        });

        let (mcp_connected, health, health_detail, shadow_config_path) =
            if effective_format == ConfigFormat::ManualOnly {
                (
                    false,
                    McpHealth::Manual,
                    adapter.entry.manual_hint.clone(),
                    None,
                )
            } else if let Some(cmd) = primary_cmd {
                if !commands_match(&cmd, &env.exe) {
                    (
                        true,
                        McpHealth::StalePath,
                        Some("指向旧程序路径，点修复更新".to_owned()),
                        None,
                    )
                } else if adapter.entry.claude_mcpjson_approve
                    && env
                        .project_root
                        .as_deref()
                        .is_some_and(|root| !claude_mcpjson_approved(root))
                {
                    (
                        true,
                        McpHealth::StalePath,
                        Some("缺少项目 MCP 自动放行，点修复补齐".to_owned()),
                        None,
                    )
                } else {
                    (true, McpHealth::Connected, None, None)
                }
            } else if let Some(sh) = shadow {
                let detail = if sh.legacy {
                    "配置写在旧路径，点修复迁入生效文件"
                } else {
                    "配置写在非优先路径，点修复迁入生效文件"
                };
                (
                    false,
                    McpHealth::ShadowConfig,
                    Some(detail.to_owned()),
                    Some(display_path(&sh.path)),
                )
            } else {
                (false, McpHealth::Disconnected, None, None)
            };

        let (hook_supported, hook_connected, hook_label, hook_config_path) =
            if let Some(ref h) = adapter.entry.hook {
                let (conn, hpath) = inspect_hook_connected(h, env);
                let supported = hpath.is_some();
                (
                    supported,
                    conn,
                    Some(h.label.clone()),
                    hpath.as_deref().map(display_path),
                )
            } else {
                (false, false, None, None)
            };

        let can_auto_connect =
            effective_format != ConfigFormat::ManualOnly && adapter.primary.is_some();
        let note = health_detail
            .clone()
            .or_else(|| adapter.entry.manual_hint.clone())
            .or_else(|| config_path.clone())
            .unwrap_or_default();

        out.push(AgentMcpStatus {
            agent: adapter.entry.id,
            label: adapter.entry.label,
            scope: adapter.entry.scope,
            installed,
            mcp_connected,
            health,
            health_detail,
            shadow_config_path,
            format: effective_format,
            custom_path: adapter.custom_path,
            custom_agent: adapter.custom_agent,
            hook_supported,
            hook_connected,
            hook_label,
            hook_config_path,
            can_auto_connect,
            config_path,
            manual_snippet: manual_snippet_for(effective_format, &env.exe),
            note,
        });
    }

    out
}

pub fn set_agent_mcp_connection_with_env(
    usage_dir: &Path,
    agent: &str,
    env: &ResolveEnv,
    connect: bool,
) -> Result<String, String> {
    let adapters = load_effective_adapters(usage_dir, env);
    let adapter = adapters
        .into_iter()
        .find(|a| a.entry.id == agent)
        .ok_or_else(|| "MCP_AGENT_UNSUPPORTED".to_owned())?;

    let primary = adapter.primary.as_ref().ok_or_else(|| {
        if adapter.entry.scope == "project" {
            "PROJECT_REQUIRED_FOR_MCP".to_owned()
        } else {
            "MCP_CONFIG_PATH_UNAVAILABLE".to_owned()
        }
    })?;
    if primary.format == ConfigFormat::ManualOnly {
        return Err("MCP_MANUAL_ONLY".to_owned());
    }

    let primary_key = path_dedup_key(&primary.path);
    if connect {
        update_candidate_file(usage_dir, primary, &env.exe, true)?;
        // Clean up any legacy/shadow entries so old dead configs don't linger.
        for other in &adapter.all_candidates {
            if path_dedup_key(&other.path) != primary_key
                && extract_helm_command_from_file(&other.path, other.format).is_some()
            {
                let _ = update_candidate_file(usage_dir, other, &env.exe, false);
            }
        }
    } else {
        // Disconnect cleanly from primary AND every shadow candidate that contains helm.
        if extract_helm_command_from_file(&primary.path, primary.format).is_some() {
            update_candidate_file(usage_dir, primary, &env.exe, false)?;
        }
        for other in &adapter.all_candidates {
            if path_dedup_key(&other.path) != primary_key
                && extract_helm_command_from_file(&other.path, other.format).is_some()
            {
                update_candidate_file(usage_dir, other, &env.exe, false)?;
            }
        }
    }

    if adapter.entry.claude_mcpjson_approve {
        if let Some(ref root) = env.project_root {
            let _ = sync_claude_mcpjson_approval(usage_dir, root, connect);
        }
    }

    Ok(display_path(&primary.path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn make_env(home: &Path, appdata: &Path, project: &Path, exe: &str) -> ResolveEnv {
        ResolveEnv {
            home: Some(home.to_path_buf()),
            appdata: Some(appdata.to_path_buf()),
            local_appdata: Some(appdata.to_path_buf()),
            project_root: Some(project.to_path_buf()),
            exe: exe.to_owned(),
            env_overrides: BTreeMap::new(),
            check_path_bins: false,
        }
    }

    #[test]
    fn antigravity_detects_shadow_legacy_config_and_migrates_to_active_config_dir() {
        let dir = tempdir().unwrap();
        let usage = dir.path().join("usage");
        let home = dir.path().join("home");
        let appdata = dir.path().join("appdata");
        let proj = dir.path().join("proj");
        fs::create_dir_all(home.join(".gemini/config")).unwrap();
        fs::create_dir_all(home.join(".gemini/antigravity")).unwrap();
        fs::write(home.join(".gemini/config/mcp_config.json"), "{\n  \"mcpServers\": {}\n}\n").unwrap();
        // Legacy shadow config written by old Helm version:
        fs::write(
            home.join(".gemini/antigravity/mcp_config.json"),
            r#"{"mcpServers":{"helm":{"command":"D:\\Helm\\helm.exe","args":["--mcp-server"]}}}"#,
        )
        .unwrap();

        let env = make_env(&home, &appdata, &proj, r"D:\Helm\helm.exe");
        let list = inspect_agent_mcp_statuses_with_env(&usage, &env);
        let agy = list.iter().find(|a| a.agent == "antigravity").unwrap();
        assert!(!agy.mcp_connected, "must NOT report connected when only in legacy shadow");
        assert_eq!(agy.health, McpHealth::ShadowConfig);
        assert!(agy.config_path.as_deref().unwrap().contains(".gemini"));
        assert!(agy.config_path.as_deref().unwrap().contains("config"));
        assert!(agy.shadow_config_path.as_deref().unwrap().contains("antigravity"));

        // Repair / connect migrates into active ~/.gemini/config/mcp_config.json and cleans legacy!
        set_agent_mcp_connection_with_env(&usage, "antigravity", &env, true).unwrap();
        let active_raw = fs::read_to_string(home.join(".gemini/config/mcp_config.json")).unwrap();
        let active_val = parse_jsonc_object(&active_raw).unwrap();
        assert_eq!(active_val["mcpServers"]["helm"]["command"], r"D:\Helm\helm.exe");
        let legacy_raw = fs::read_to_string(home.join(".gemini/antigravity/mcp_config.json")).unwrap();
        let legacy_val = parse_jsonc_object(&legacy_raw).unwrap();
        assert!(legacy_val["mcpServers"].get("helm").is_none());

        let after = inspect_agent_mcp_statuses_with_env(&usage, &env);
        let agy2 = after.iter().find(|a| a.agent == "antigravity").unwrap();
        assert!(agy2.mcp_connected);
        assert_eq!(agy2.health, McpHealth::Connected);
    }

    #[test]
    fn opencode_and_mimo_prefer_jsonc_and_preserve_comments() {
        let dir = tempdir().unwrap();
        let usage = dir.path().join("usage");
        let home = dir.path().join("home");
        let appdata = dir.path().join("appdata");
        let proj = dir.path().join("proj");
        fs::create_dir_all(home.join(".config/opencode")).unwrap();
        fs::create_dir_all(home.join(".config/mimocode")).unwrap();
        fs::write(
            home.join(".config/opencode/opencode.json"),
            r#"{"provider": {}}"#,
        )
        .unwrap();
        fs::write(
            home.join(".config/opencode/opencode.jsonc"),
            "{\n  // keep my opencode comment\n  \"mcp\": {\n    \"ctx\": { \"type\": \"local\", \"command\": [\"npx\", \"ctx\"] }\n  }\n}\n",
        )
        .unwrap();
        fs::write(
            home.join(".config/mimocode/mimocode.jsonc"),
            "{\n  // keep my mimo comment\n  \"$schema\": \"https://mimo.xiaomi.com/schema.json\"\n}\n",
        )
        .unwrap();

        let env = make_env(&home, &appdata, &proj, r"D:\Helm\helm.exe");
        for id in ["opencode", "mimo"] {
            let written = set_agent_mcp_connection_with_env(&usage, id, &env, true).unwrap();
            assert!(written.ends_with(".jsonc"), "{id} should target .jsonc, got {written}");
        }
        let oc = fs::read_to_string(home.join(".config/opencode/opencode.jsonc")).unwrap();
        assert!(oc.contains("// keep my opencode comment"));
        let oc_v = parse_jsonc_object(&oc).unwrap();
        assert_eq!(oc_v["mcp"]["helm"]["command"][0], r"D:\Helm\helm.exe");
        assert_eq!(oc_v["mcp"]["ctx"]["type"], "local");

        let mimo = fs::read_to_string(home.join(".config/mimocode/mimocode.jsonc")).unwrap();
        assert!(mimo.contains("// keep my mimo comment"));
        let mimo_v = parse_jsonc_object(&mimo).unwrap();
        assert_eq!(mimo_v["mcp"]["helm"]["enabled"], true);

        // Disconnect removes helm while keeping comment & sibling entries
        set_agent_mcp_connection_with_env(&usage, "opencode", &env, false).unwrap();
        let oc_after = fs::read_to_string(home.join(".config/opencode/opencode.jsonc")).unwrap();
        assert!(oc_after.contains("// keep my opencode comment"));
        assert!(parse_jsonc_object(&oc_after).unwrap()["mcp"].get("helm").is_none());
    }

    #[test]
    fn supports_all_17_autoconnect_agents_and_5_hook_protocols() {
        let dir = tempdir().unwrap();
        let usage = dir.path().join("usage");
        let home = dir.path().join("home");
        let appdata = dir.path().join("appdata");
        let proj = dir.path().join("proj");
        fs::create_dir_all(&proj).unwrap();
        fs::create_dir_all(home.join(".qoder-cn")).unwrap();
        fs::write(home.join(".qoder-cn/settings.json"), "{}\n").unwrap();
        fs::create_dir_all(home.join(".zcode/cli")).unwrap();
        fs::write(home.join(".zcode/cli/config.json"), r#"{"mcp":{"servers":{"existing":{"command":"node"}}}}"#).unwrap();

        let env = make_env(&home, &appdata, &proj, r"D:\Helm\helm.exe");
        let all = inspect_agent_mcp_statuses_with_env(&usage, &env);
        assert_eq!(all.len(), 18, "all 18 Helm catalog agents must be represented");

        // Verify Qoder auto-selected ~/.qoder-cn/settings.json dynamically!
        let qoder = all.iter().find(|a| a.agent == "qoder").unwrap();
        assert!(qoder.config_path.as_deref().unwrap().contains(".qoder-cn"));

        // Connect and disconnect every auto-connectable agent
        for item in &all {
            if !item.can_auto_connect {
                assert_eq!(item.agent, "deepseek");
                continue;
            }
            set_agent_mcp_connection_with_env(&usage, &item.agent, &env, true)
                .unwrap_or_else(|e| panic!("connect {} failed: {}", item.agent, e));
        }

        let connected = inspect_agent_mcp_statuses_with_env(&usage, &env);
        for item in &connected {
            if item.can_auto_connect {
                assert!(item.mcp_connected, "{} should be connected", item.agent);
                assert_eq!(item.health, McpHealth::Connected, "{} health", item.agent);
            }
        }

        // Verify Claude auto-added enabledMcpjsonServers
        let claude_local = fs::read_to_string(proj.join(".claude/settings.local.json")).unwrap();
        assert!(claude_local.contains("enabledMcpjsonServers"));
        assert!(claude_local.contains("\"helm\""));

        // Verify ZCode preserved existing nested server
        let zcode_raw = fs::read_to_string(home.join(".zcode/cli/config.json")).unwrap();
        let zcode_v = parse_jsonc_object(&zcode_raw).unwrap();
        assert_eq!(zcode_v["mcp"]["servers"]["existing"]["command"], "node");
        assert_eq!(zcode_v["mcp"]["servers"]["helm"]["command"], r"D:\Helm\helm.exe");

        // Verify stale binary path detection when Helm exe moves
        let moved_env = make_env(&home, &appdata, &proj, r"E:\Moved\helm.exe");
        let stale_list = inspect_agent_mcp_statuses_with_env(&usage, &moved_env);
        let codex_stale = stale_list.iter().find(|a| a.agent == "codex").unwrap();
        assert_eq!(codex_stale.health, McpHealth::StalePath);

        // Verify all 5 hook-capable agents connect and disconnect cleanly
        for hook_agent in ["claude", "codex", "gemini", "qoder", "cursor"] {
            set_agent_hooks_with_env(&usage, hook_agent, &env, true).unwrap();
        }
        let with_hooks = inspect_agent_mcp_statuses_with_env(&usage, &env);
        for hook_agent in ["claude", "codex", "gemini", "qoder", "cursor"] {
            let st = with_hooks.iter().find(|a| a.agent == hook_agent).unwrap();
            assert!(st.hook_supported && st.hook_connected, "{hook_agent} hook should be on");
        }
        for hook_agent in ["claude", "codex", "gemini", "qoder", "cursor"] {
            set_agent_hooks_with_env(&usage, hook_agent, &env, false).unwrap();
        }

        // Disconnect all
        for item in &all {
            if item.can_auto_connect {
                set_agent_mcp_connection_with_env(&usage, &item.agent, &env, false).unwrap();
            }
        }
        let final_list = inspect_agent_mcp_statuses_with_env(&usage, &env);
        assert!(final_list.iter().all(|a| !a.mcp_connected && !a.hook_connected));
        assert!(!home.join(".continue/mcpServers/helm.yaml").exists());
    }

    #[test]
    fn custom_path_override_and_custom_third_party_agent_work_and_block_sensitive_files() {
        let dir = tempdir().unwrap();
        let usage = dir.path().join("usage");
        let home = dir.path().join("home");
        let appdata = dir.path().join("appdata");
        let proj = dir.path().join("proj");

        // Reject sensitive files & traversal
        let bad_claude = home.join(".claude.json");
        assert!(set_agent_config_override(&usage, "claude", bad_claude.to_str().unwrap(), None).is_err());
        let bad_auth = home.join("auth.json");
        assert!(set_agent_config_override(&usage, "cursor", bad_auth.to_str().unwrap(), None).is_err());

        // Add custom third-party agent (e.g. Windsurf)
        let custom_file = home.join(".codeium/windsurf/mcp_config.json");
        upsert_custom_agent_adapter(
            &usage,
            "windsurf",
            "Windsurf",
            custom_file.to_str().unwrap(),
            ConfigFormat::JsonMcpServers,
        )
        .unwrap();

        let env = make_env(&home, &appdata, &proj, r"D:\Helm\helm.exe");
        set_agent_mcp_connection_with_env(&usage, "custom-windsurf", &env, true).unwrap();
        let list = inspect_agent_mcp_statuses_with_env(&usage, &env);
        let ws = list.iter().find(|a| a.agent == "custom-windsurf").unwrap();
        assert!(ws.custom_agent && ws.mcp_connected && ws.health == McpHealth::Connected);

        // Env override for Codex beats default ~/.codex/config.toml
        let alt_codex_dir = dir.path().join("alt-codex");
        let mut env_ov = env.clone();
        env_ov
            .env_overrides
            .insert("CODEX_HOME".to_owned(), alt_codex_dir.to_string_lossy().into_owned());
        let written = set_agent_mcp_connection_with_env(&usage, "codex", &env_ov, true).unwrap();
        assert!(written.contains("alt-codex"));
        assert!(alt_codex_dir.join("config.toml").is_file());
    }

    #[test]
    fn ignores_skills_only_dirs_empty_stubs_and_flags_unapproved_claude_mcp() {
        let dir = tempdir().unwrap();
        let usage = dir.path().join("usage");
        let home = dir.path().join("home");
        let appdata = dir.path().join("appdata");
        let proj = dir.path().join("proj");
        fs::create_dir_all(&proj).unwrap();

        // Skills-only dirs synced by third-party skill tools must NOT trigger false installation.
        fs::create_dir_all(home.join(".qwen/skills/demo")).unwrap();
        fs::create_dir_all(home.join(".continue/skills/demo")).unwrap();
        // Empty stub `~/.gemini/settings.json` with zero servers must NOT falsely detect Gemini CLI.
        fs::create_dir_all(home.join(".gemini")).unwrap();
        fs::write(home.join(".gemini/settings.json"), "{\n  \"mcpServers\": {}\n}\n").unwrap();
        // Legacy Claude `.mcp.json` without `enabledMcpjsonServers` approval in `.claude/settings.local.json`.
        fs::write(
            proj.join(".mcp.json"),
            r#"{"mcpServers":{"helm":{"command":"D:\\Helm\\helm.exe","args":["--mcp-server"]}}}"#,
        )
        .unwrap();

        let env = make_env(&home, &appdata, &proj, r"D:\Helm\helm.exe");
        let list = inspect_agent_mcp_statuses_with_env(&usage, &env);

        assert!(!list.iter().find(|a| a.agent == "qwen").unwrap().installed);
        assert!(!list.iter().find(|a| a.agent == "continue").unwrap().installed);
        assert!(!list.iter().find(|a| a.agent == "gemini").unwrap().installed);

        let wb = list.iter().find(|a| a.agent == "workbuddy").unwrap();
        assert!(wb
            .config_path
            .as_deref()
            .unwrap()
            .replace('\\', "/")
            .ends_with("/.workbuddy/mcp.json"));

        // WorkBuddy real connector subdir (`connectors/*/mcp.json`) takes priority over legacy `~/.workbuddy/mcp.json`
        fs::create_dir_all(home.join(".workbuddy/connectors/default")).unwrap();
        fs::write(home.join(".workbuddy/mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
        fs::write(home.join(".workbuddy/connectors/default/mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
        let list_wb = inspect_agent_mcp_statuses_with_env(&usage, &env);
        let wb_conn = list_wb.iter().find(|a| a.agent == "workbuddy").unwrap();
        assert!(
            wb_conn
                .config_path
                .as_deref()
                .unwrap()
                .replace('\\', "/")
                .ends_with("/.workbuddy/connectors/default/mcp.json"),
            "WorkBuddy connector subdir config must outrank legacy mcp.json: {:?}",
            wb_conn.config_path
        );

        let claude = list.iter().find(|a| a.agent == "claude").unwrap();
        assert!(claude.mcp_connected);
        assert_eq!(claude.health, McpHealth::StalePath);
        assert!(claude.health_detail.as_deref().unwrap().contains("自动放行"));

        // Repair writes `enabledMcpjsonServers: ["helm"]` and clears health warning.
        set_agent_mcp_connection_with_env(&usage, "claude", &env, true).unwrap();
        let after = inspect_agent_mcp_statuses_with_env(&usage, &env);
        let claude_after = after.iter().find(|a| a.agent == "claude").unwrap();
        assert_eq!(claude_after.health, McpHealth::Connected);

        // Qoder CN and MiMo Code respect their real env overrides (`QODERCN_CONFIG_DIR`, `MIMOCODE_CONFIG_DIR`).
        let mut env_cn = env.clone();
        env_cn.env_overrides.insert(
            "QODERCN_CONFIG_DIR".to_owned(),
            dir.path().join("qodercn-custom").to_string_lossy().into_owned(),
        );
        env_cn.env_overrides.insert(
            "MIMOCODE_CONFIG_DIR".to_owned(),
            dir.path().join("mimo-custom").to_string_lossy().into_owned(),
        );
        let cn_list = inspect_agent_mcp_statuses_with_env(&usage, &env_cn);
        assert!(cn_list.iter().find(|a| a.agent == "qoder").unwrap().config_path.as_deref().unwrap().contains("qodercn-custom"));
        assert!(cn_list.iter().find(|a| a.agent == "mimo").unwrap().config_path.as_deref().unwrap().contains("mimo-custom"));
    }
}
