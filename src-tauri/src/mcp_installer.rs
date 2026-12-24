//! Safe, reversible one-click MCP & runtime-hook connector for local AI Coding Agents.
//!
//! Security invariants:
//! - ALWAYS backs up existing config files under `<usage_dir>/mesh/config-backups/` before writing.
//! - NEVER touches `~/.claude.json` or any authentication/token files (Claude Code uses project-level `.mcp.json` and `.claude/settings.local.json`).
//! - Only manages the dedicated `helm` server entry; preserves every other user MCP server & setting.

use project_workspace::display_path;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMcpStatus {
    pub agent: String,
    pub label: String,
    pub scope: String, // "user" | "project"
    pub installed: bool,
    pub mcp_connected: bool,
    pub hook_supported: bool,
    pub hook_connected: bool,
    pub can_auto_connect: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
    pub manual_snippet: String,
    pub note: String,
}

fn user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub fn helm_executable_str() -> String {
    std::env::current_exe()
        .map(|p| display_path(&p))
        .unwrap_or_else(|_| "helm.exe".to_owned())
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

fn write_text_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "MCP_CONFIG_DIR_FAILED".to_owned())?;
    }
    let tmp = path.with_extension(format!("helm.tmp.{}", std::process::id()));
    fs::write(&tmp, content.as_bytes()).map_err(|_| "MCP_CONFIG_WRITE_FAILED".to_owned())?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|_| {
            let _ = fs::remove_file(&tmp);
            "MCP_CONFIG_RENAME_FAILED".to_owned()
        })?;
    }
    Ok(())
}

fn read_json_object(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| json!({}))
}

/// Fail-closed JSON object reader for write paths: refuses to overwrite an existing
/// config containing JSONC comments, trailing commas, or syntax errors so user settings
/// are never silently wiped.
fn read_json_object_strict(path: &Path) -> Result<Value, String> {
    if !path.exists() {
        return Ok(json!({}));
    }
    let raw = fs::read_to_string(path).map_err(|_| "MCP_CONFIG_READ_FAILED".to_owned())?;
    if raw.trim().is_empty() {
        return Ok(json!({}));
    }
    let val = serde_json::from_str::<Value>(&raw).map_err(|_| "MCP_CONFIG_INVALID_JSON".to_owned())?;
    if !val.is_object() {
        return Err("MCP_CONFIG_INVALID_JSON".to_owned());
    }
    Ok(val)
}

fn json_has_helm_mcp(path: &Path, root_key: &str) -> bool {
    let val = read_json_object(path);
    val.get(root_key)
        .and_then(Value::as_object)
        .is_some_and(|m| m.contains_key("helm"))
}

fn update_json_mcp_file(
    usage_dir: &Path,
    path: &Path,
    root_key: &str,
    entry: Value,
    connect: bool,
) -> Result<(), String> {
    let mut root = read_json_object_strict(path)?;
    backup_before_write(usage_dir, path);
    let obj = root
        .as_object_mut()
        .ok_or_else(|| "MCP_CONFIG_INVALID_JSON".to_owned())?;
    if connect {
        let servers = obj
            .entry(root_key.to_owned())
            .or_insert_with(|| json!({}));
        if !servers.is_object() {
            *servers = json!({});
        }
        if let Some(map) = servers.as_object_mut() {
            map.insert("helm".to_owned(), entry);
        }
    } else if let Some(map) = obj.get_mut(root_key).and_then(Value::as_object_mut) {
        map.remove("helm");
    }
    let rendered =
        serde_json::to_string_pretty(&root).map_err(|_| "MCP_CONFIG_ENCODE_FAILED".to_owned())?;
    write_text_atomic(path, &format!("{rendered}\n"))
}

const CODEX_TOML_BEGIN: &str = "# >>> helm-mcp-start";
const CODEX_TOML_END: &str = "# <<< helm-mcp-end";

fn codex_toml_has_helm(path: &Path) -> bool {
    fs::read_to_string(path)
        .map(|s| s.contains("[mcp_servers.helm]") || s.contains(CODEX_TOML_BEGIN))
        .unwrap_or(false)
}

fn update_codex_toml_mcp(usage_dir: &Path, path: &Path, exe: &str, connect: bool) -> Result<(), String> {
    backup_before_write(usage_dir, path);
    let existing = fs::read_to_string(path).unwrap_or_default();
    let mut cleaned = existing.clone();
    if let (Some(start), Some(end)) = (cleaned.find(CODEX_TOML_BEGIN), cleaned.find(CODEX_TOML_END)) {
        let after = end + CODEX_TOML_END.len();
        cleaned.replace_range(start..after, "");
    }
    // Always strip any bare [mcp_servers.helm] section so reconnecting never creates duplicate TOML keys.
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
    write_text_atomic(path, &next)
}

fn claude_project_hooks_connected(project_root: &Path) -> bool {
    let settings = project_root.join(".claude").join("settings.local.json");
    fs::read_to_string(settings)
        .map(|s| s.contains("--hook") && s.contains("pre-tool-use"))
        .unwrap_or(false)
}

pub fn update_claude_project_hooks(
    usage_dir: &Path,
    project_root: &Path,
    connect: bool,
) -> Result<bool, String> {
    let settings_path = project_root.join(".claude").join("settings.local.json");
    let mut root = read_json_object_strict(&settings_path)
        .map_err(|_| "HOOK_CONFIG_INVALID_JSON".to_owned())?;
    backup_before_write(usage_dir, &settings_path);
    let exe = helm_executable_str();
    let obj = root
        .as_object_mut()
        .ok_or_else(|| "HOOK_CONFIG_INVALID_JSON".to_owned())?;
    let hooks = obj.entry("hooks".to_owned()).or_insert_with(|| json!({}));
    if !hooks.is_object() {
        *hooks = json!({});
    }
    let hooks_map = hooks.as_object_mut().unwrap();

    for (event, arg) in [("PreToolUse", "pre-tool-use"), ("Stop", "stop")] {
        let arr = hooks_map
            .entry(event.to_owned())
            .or_insert_with(|| json!([]));
        if !arr.is_array() {
            *arr = json!([]);
        }
        let list = arr.as_array_mut().unwrap();
        // Remove previous Helm entries first (idempotent).
        list.retain(|entry| {
            let text = entry.to_string();
            !(text.contains("--hook") && (text.contains("pre-tool-use") || text.contains("\"stop\"") || text.contains("--hook stop")))
        });
        if connect {
            let cmd = format!("\"{exe}\" --hook {arg}");
            let entry = if event == "PreToolUse" {
                json!({
                    "matcher": "Edit|Write|MultiEdit",
                    "hooks": [{ "type": "command", "command": cmd }]
                })
            } else {
                json!({
                    "hooks": [{ "type": "command", "command": cmd }]
                })
            };
            list.push(entry);
        }
    }

    let rendered =
        serde_json::to_string_pretty(&root).map_err(|_| "HOOK_CONFIG_ENCODE_FAILED".to_owned())?;
    write_text_atomic(&settings_path, &format!("{rendered}\n"))?;
    Ok(connect)
}

fn standard_mcp_json_snippet(exe: &str) -> String {
    serde_json::to_string_pretty(&json!({
        "mcpServers": {
            "helm": {
                "command": exe,
                "args": ["--mcp-server"]
            }
        }
    }))
    .unwrap_or_default()
}

pub fn inspect_agent_mcp_statuses(project_root: Option<&Path>) -> Vec<AgentMcpStatus> {
    let exe = helm_executable_str();
    let home = user_home();
    let snippet_json = standard_mcp_json_snippet(&exe);
    let codex_snippet = format!(
        "[mcp_servers.helm]\ncommand = \"{}\"\nargs = [\"--mcp-server\"]",
        exe.replace('\\', "\\\\")
    );
    let opencode_snippet = serde_json::to_string_pretty(&json!({
        "mcp": {
            "helm": {
                "type": "local",
                "command": [exe, "--mcp-server"],
                "enabled": true
            }
        }
    }))
    .unwrap_or_default();

    let mut out = Vec::new();

    // 1. Antigravity
    let agy_cfg = home
        .as_ref()
        .map(|h| h.join(".gemini").join("antigravity").join("mcp_config.json"));
    let agy_installed = home
        .as_ref()
        .is_some_and(|h| h.join(".gemini").join("antigravity").is_dir());
    let agy_connected = agy_cfg
        .as_ref()
        .is_some_and(|p| json_has_helm_mcp(p, "mcpServers"));
    out.push(AgentMcpStatus {
        agent: "antigravity".to_owned(),
        label: "Antigravity".to_owned(),
        scope: "user".to_owned(),
        installed: agy_installed,
        mcp_connected: agy_connected,
        hook_supported: false,
        hook_connected: false,
        can_auto_connect: agy_cfg.is_some(),
        config_path: agy_cfg.as_deref().map(display_path),
        manual_snippet: snippet_json.clone(),
        note: "写入 ~/.gemini/antigravity/mcp_config.json 的 mcpServers.helm，备份原文件后可随时撤回".to_owned(),
    });

    // 2. Claude Code (strictly project-level .mcp.json + .claude/settings.local.json; never ~/.claude.json)
    let claude_mcp_cfg = project_root.map(|r| r.join(".mcp.json"));
    let claude_installed = helm_governance::find_executable(&["claude.cmd", "claude.exe", "claude"], &[]).is_some()
        || home.as_ref().is_some_and(|h| h.join(".claude").is_dir());
    let claude_connected = claude_mcp_cfg
        .as_ref()
        .is_some_and(|p| json_has_helm_mcp(p, "mcpServers"));
    let claude_hooks = project_root.is_some_and(claude_project_hooks_connected);
    out.push(AgentMcpStatus {
        agent: "claude".to_owned(),
        label: "Claude Code".to_owned(),
        scope: "project".to_owned(),
        installed: claude_installed,
        mcp_connected: claude_connected,
        hook_supported: project_root.is_some(),
        hook_connected: claude_hooks,
        can_auto_connect: claude_mcp_cfg.is_some(),
        config_path: claude_mcp_cfg.as_deref().map(display_path),
        manual_snippet: snippet_json.clone(),
        note: "项目级接入（.mcp.json 与 .claude/settings.local.json 实时越界护栏），绝不触碰 ~/.claude.json".to_owned(),
    });

    // 3. Codex
    let codex_cfg = home.as_ref().map(|h| h.join(".codex").join("config.toml"));
    let codex_installed = helm_governance::find_executable(&["codex.cmd", "codex.exe", "codex"], &[]).is_some()
        || home.as_ref().is_some_and(|h| h.join(".codex").is_dir());
    let codex_connected = codex_cfg.as_ref().is_some_and(|p| codex_toml_has_helm(p));
    out.push(AgentMcpStatus {
        agent: "codex".to_owned(),
        label: "Codex".to_owned(),
        scope: "user".to_owned(),
        installed: codex_installed,
        mcp_connected: codex_connected,
        hook_supported: false,
        hook_connected: false,
        can_auto_connect: codex_cfg.is_some(),
        config_path: codex_cfg.as_deref().map(display_path),
        manual_snippet: codex_snippet,
        note: "写入 ~/.codex/config.toml 独立标记区块 [mcp_servers.helm]，保留全部原有设置".to_owned(),
    });

    // 4. Cursor
    let cursor_cfg = home.as_ref().map(|h| h.join(".cursor").join("mcp.json"));
    let cursor_installed = helm_governance::find_executable(&["cursor.cmd", "cursor.exe", "cursor"], &[]).is_some()
        || home.as_ref().is_some_and(|h| h.join(".cursor").is_dir());
    let cursor_connected = cursor_cfg
        .as_ref()
        .is_some_and(|p| json_has_helm_mcp(p, "mcpServers"));
    out.push(AgentMcpStatus {
        agent: "cursor".to_owned(),
        label: "Cursor".to_owned(),
        scope: "user".to_owned(),
        installed: cursor_installed,
        mcp_connected: cursor_connected,
        hook_supported: false,
        hook_connected: false,
        can_auto_connect: cursor_cfg.is_some(),
        config_path: cursor_cfg.as_deref().map(display_path),
        manual_snippet: snippet_json.clone(),
        note: "写入 ~/.cursor/mcp.json，Cursor Composer / Agent 模式可直接调用 Helm 审查与清理工具".to_owned(),
    });

    // 5. OpenCode
    let oc_cfg = home
        .as_ref()
        .map(|h| h.join(".config").join("opencode").join("opencode.json"));
    let oc_installed = helm_governance::find_executable(&["opencode.cmd", "opencode.exe", "opencode"], &[]).is_some()
        || home.as_ref().is_some_and(|h| h.join(".config").join("opencode").is_dir());
    let oc_connected = oc_cfg
        .as_ref()
        .is_some_and(|p| json_has_helm_mcp(p, "mcp"));
    out.push(AgentMcpStatus {
        agent: "opencode".to_owned(),
        label: "OpenCode".to_owned(),
        scope: "user".to_owned(),
        installed: oc_installed,
        mcp_connected: oc_connected,
        hook_supported: false,
        hook_connected: false,
        can_auto_connect: oc_cfg.is_some(),
        config_path: oc_cfg.as_deref().map(display_path),
        manual_snippet: opencode_snippet,
        note: "写入 ~/.config/opencode/opencode.json 的 mcp.helm 本地连接项".to_owned(),
    });

    // 6. Gemini CLI
    let gemini_cfg = home.as_ref().map(|h| h.join(".gemini").join("settings.json"));
    let gemini_installed = helm_governance::find_executable(&["gemini.cmd", "gemini.exe", "gemini"], &[]).is_some()
        || home.as_ref().is_some_and(|h| h.join(".gemini").join("settings.json").is_file());
    let gemini_connected = gemini_cfg
        .as_ref()
        .is_some_and(|p| json_has_helm_mcp(p, "mcpServers"));
    out.push(AgentMcpStatus {
        agent: "gemini".to_owned(),
        label: "Gemini CLI".to_owned(),
        scope: "user".to_owned(),
        installed: gemini_installed,
        mcp_connected: gemini_connected,
        hook_supported: false,
        hook_connected: false,
        can_auto_connect: gemini_cfg.is_some(),
        config_path: gemini_cfg.as_deref().map(display_path),
        manual_snippet: snippet_json,
        note: "写入 ~/.gemini/settings.json 的 mcpServers.helm".to_owned(),
    });

    out
}

pub fn set_agent_mcp_connection(
    usage_dir: &Path,
    agent: &str,
    project_root: Option<&Path>,
    connect: bool,
) -> Result<String, String> {
    let exe = helm_executable_str();
    let home = user_home().ok_or_else(|| "USER_HOME_UNAVAILABLE".to_owned())?;
    let std_entry = json!({
        "command": exe,
        "args": ["--mcp-server"]
    });
    match agent {
        "antigravity" => {
            let p = home.join(".gemini").join("antigravity").join("mcp_config.json");
            update_json_mcp_file(usage_dir, &p, "mcpServers", std_entry, connect)?;
            Ok(display_path(&p))
        }
        "claude" => {
            let root = project_root.ok_or_else(|| "PROJECT_REQUIRED_FOR_CLAUDE_MCP".to_owned())?;
            let p = root.join(".mcp.json");
            update_json_mcp_file(usage_dir, &p, "mcpServers", std_entry, connect)?;
            Ok(display_path(&p))
        }
        "codex" => {
            let p = home.join(".codex").join("config.toml");
            update_codex_toml_mcp(usage_dir, &p, &exe, connect)?;
            Ok(display_path(&p))
        }
        "cursor" => {
            let p = home.join(".cursor").join("mcp.json");
            update_json_mcp_file(usage_dir, &p, "mcpServers", std_entry, connect)?;
            Ok(display_path(&p))
        }
        "opencode" => {
            let p = home.join(".config").join("opencode").join("opencode.json");
            let entry = json!({
                "type": "local",
                "command": [exe, "--mcp-server"],
                "enabled": true
            });
            update_json_mcp_file(usage_dir, &p, "mcp", entry, connect)?;
            Ok(display_path(&p))
        }
        "gemini" => {
            let p = home.join(".gemini").join("settings.json");
            update_json_mcp_file(usage_dir, &p, "mcpServers", std_entry, connect)?;
            Ok(display_path(&p))
        }
        _ => Err("MCP_AGENT_UNSUPPORTED".to_owned()),
    }
}
