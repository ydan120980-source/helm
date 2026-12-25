//! Thin Tauri host adapter over `helm_agent_mesh::mcp_adapters`.
//!
//! All adapter definitions, env-var overrides, JSONC comment-preserving edits, health checks,
//! multi-agent hook installers, and user custom-path overrides live declaratively inside
//! `crates/helm-agent-mesh/src/mcp_adapters.rs` + `default_mcp_adapters.json`.

use helm_agent_mesh::{
    clear_agent_config_override, inspect_agent_mcp_statuses_with_env, remove_custom_agent_adapter,
    set_agent_config_override, set_agent_hooks_with_env, set_agent_mcp_connection_with_env,
    upsert_custom_agent_adapter, AgentMcpStatus, ConfigFormat, ResolveEnv,
};
use project_workspace::display_path;
use std::path::Path;

pub fn helm_executable_str() -> String {
    std::env::current_exe()
        .map(|p| display_path(&p))
        .unwrap_or_else(|_| "helm.exe".to_owned())
}

fn system_env(project_root: Option<&Path>) -> ResolveEnv {
    ResolveEnv::from_system(project_root, helm_executable_str())
}

pub fn inspect_agent_mcp_statuses(
    usage_dir: &Path,
    project_root: Option<&Path>,
) -> Vec<AgentMcpStatus> {
    inspect_agent_mcp_statuses_with_env(usage_dir, &system_env(project_root))
}

pub fn set_agent_mcp_connection(
    usage_dir: &Path,
    agent: &str,
    project_root: Option<&Path>,
    connect: bool,
) -> Result<String, String> {
    set_agent_mcp_connection_with_env(usage_dir, agent, &system_env(project_root), connect)
}

pub fn update_agent_project_hooks(
    usage_dir: &Path,
    agent: &str,
    project_root: &Path,
    connect: bool,
) -> Result<bool, String> {
    set_agent_hooks_with_env(usage_dir, agent, &system_env(Some(project_root)), connect)
}

pub fn save_agent_path_override(
    usage_dir: &Path,
    agent: &str,
    config_path: &str,
    format: Option<ConfigFormat>,
) -> Result<(), String> {
    set_agent_config_override(usage_dir, agent, config_path, format).map(|_| ())
}

pub fn reset_agent_path_override(usage_dir: &Path, agent: &str) -> Result<(), String> {
    clear_agent_config_override(usage_dir, agent).map(|_| ())
}

pub fn save_custom_agent(
    usage_dir: &Path,
    label: &str,
    config_path: &str,
    format: ConfigFormat,
) -> Result<(), String> {
    upsert_custom_agent_adapter(usage_dir, "", label, config_path, format).map(|_| ())
}

pub fn delete_custom_agent(usage_dir: &Path, agent: &str) -> Result<(), String> {
    remove_custom_agent_adapter(usage_dir, agent).map(|_| ())
}
