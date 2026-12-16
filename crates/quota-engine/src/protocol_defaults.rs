use serde::Deserialize;
use std::{env, fs, path::PathBuf, sync::OnceLock};

const DEFAULTS_JSON: &str = include_str!("../../../src/quota/protocol-defaults.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolDefaults {
    pub claude_cli_fallback_version: String,
    #[serde(rename = "claudeOAuthBetaHeader")]
    pub claude_oauth_beta_header: String,
    pub zcode_fallback_version: String,
    pub gemini_web_query_signature: String,
    pub quota_user_agent: String,
    pub cursor_web_user_agent: String,
}

pub fn defaults() -> &'static ProtocolDefaults {
    static DEFAULTS: OnceLock<ProtocolDefaults> = OnceLock::new();
    DEFAULTS.get_or_init(|| {
        serde_json::from_str(DEFAULTS_JSON).expect("embedded protocol-defaults.json must be valid")
    })
}

fn valid_semver(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let trimmed = trimmed.strip_prefix('v').or_else(|| trimmed.strip_prefix('V')).unwrap_or(trimmed);
    let trimmed = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = trimmed.split('.');
    let major = parts.next()?;
    let minor = parts.next()?;
    let patch = parts.next()?;
    if parts.next().is_some()
        || !((1..=3).contains(&major.len()) && major.bytes().all(|b| b.is_ascii_digit()))
        || !((1..=4).contains(&minor.len()) && minor.bytes().all(|b| b.is_ascii_digit()))
        || !((1..=4).contains(&patch.len()) && patch.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn read_package_version(path: &PathBuf) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 512 * 1024 {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let ver = value.get("version")?.as_str()?;
    valid_semver(ver.split(['-', '+']).next().unwrap_or(ver))
}

pub fn detect_claude_cli_version() -> String {
    if let Ok(raw) = env::var("QUOTADOCK_CLAUDE_CLI_VERSION") {
        if let Some(ver) = valid_semver(&raw) {
            return ver;
        }
    }
    static DETECTED: OnceLock<String> = OnceLock::new();
    DETECTED
        .get_or_init(|| {
            let mut candidates = Vec::new();
            if let Some(appdata) = env::var_os("APPDATA") {
                candidates.push(
                    PathBuf::from(appdata)
                        .join("npm")
                        .join("node_modules")
                        .join("@anthropic-ai")
                        .join("claude-code")
                        .join("package.json"),
                );
            }
            if let Some(path_env) = env::var_os("PATH") {
                for dir in env::split_paths(&path_env) {
                    candidates.push(
                        dir.join("node_modules")
                            .join("@anthropic-ai")
                            .join("claude-code")
                            .join("package.json"),
                    );
                    if let Some(parent) = dir.parent() {
                        candidates.push(
                            parent
                                .join("lib")
                                .join("node_modules")
                                .join("@anthropic-ai")
                                .join("claude-code")
                                .join("package.json"),
                        );
                    }
                }
            }
            for file in &candidates {
                if let Some(ver) = read_package_version(file) {
                    return ver;
                }
            }
            defaults().claude_cli_fallback_version.clone()
        })
        .clone()
}

pub fn claude_oauth_user_agent() -> String {
    format!("claude-cli/{} (external, cli)", detect_claude_cli_version())
}

pub fn detect_zcode_version() -> String {
    if let Ok(raw) = env::var("QUOTADOCK_ZCODE_VERSION") {
        if let Some(ver) = valid_semver(&raw) {
            return ver;
        }
    }
    static DETECTED: OnceLock<String> = OnceLock::new();
    DETECTED
        .get_or_init(|| {
            if let Some(local) = env::var_os("LOCALAPPDATA") {
                let candidate = PathBuf::from(local)
                    .join("Programs")
                    .join("ZCode")
                    .join("resources")
                    .join("app")
                    .join("package.json");
                if let Some(ver) = read_package_version(&candidate) {
                    return ver;
                }
            }
            defaults().zcode_fallback_version.clone()
        })
        .clone()
}

pub fn zcode_user_agent() -> String {
    format!("ZCode/{}", detect_zcode_version())
}

pub fn gemini_web_query_signature() -> String {
    if let Ok(raw) = env::var("QUOTADOCK_GEMINI_WEB_SIGNATURE") {
        let trimmed = raw.trim();
        if (16..=128).contains(&trimmed.len())
            && trimmed.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-')
            })
        {
            return trimmed.to_owned();
        }
    }
    defaults().gemini_web_query_signature.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_embedded_defaults() {
        let d = defaults();
        assert!(valid_semver(&d.claude_cli_fallback_version).is_some());
        assert!(valid_semver(&d.zcode_fallback_version).is_some());
        assert!(!d.claude_oauth_beta_header.is_empty());
        assert!(claude_oauth_user_agent().starts_with("claude-cli/"));
        assert!(claude_oauth_user_agent().ends_with(" (external, cli)"));
        assert!(zcode_user_agent().starts_with("ZCode/"));
    }
}
