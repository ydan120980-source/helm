//! Explicit user-initiated local environment variable and local CLI key-file discovery
//! for quota provider adapters.
//!
//! Kept inside `quota-engine` rather than the Tauri desktop shell so provider auth rules
//! stay single-sourced and independently testable. Only invoked on explicit client-login actions,
//! never during passive usage scans.

use crate::{
    account_types::AccountError,
    agent_runtime::Environment,
    provider_vault::Secret,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

fn read_small_key_file(path: &Path) -> Option<Zeroizing<String>> {
    usage_engine::config_health::management_read(path, 4096)
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .map(|text| Zeroizing::new(text.trim().to_owned()))
        .filter(|text| !text.is_empty())
}

fn read_json_auth_file(path: &Path) -> Option<Value> {
    let bytes = usage_engine::config_health::management_read(path, 1024 * 1024)
        .ok()
        .flatten()?;
    let text = Zeroizing::new(String::from_utf8(bytes).ok()?);
    serde_json::from_str(&text).ok()
}

fn opencode_auth_key(home: &str, local_app_data: &str) -> Option<Zeroizing<String>> {
    let mut candidates = Vec::new();
    if !home.trim().is_empty() {
        candidates.push(Path::new(home).join(".local/share/opencode/auth.json"));
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            candidates.push(PathBuf::from(xdg).join("opencode/auth.json"));
        }
    }
    if !local_app_data.trim().is_empty() {
        candidates.push(Path::new(local_app_data).join("opencode/auth.json"));
    }
    for path in candidates {
        let Some(doc) = read_json_auth_file(&path) else {
            continue;
        };
        for pointer in [
            "/opencode/key",
            "/opencode/apiKey",
            "/opencode-go/key",
            "/opencode-go/apiKey",
            "/go/key",
        ] {
            if let Some(key) = doc.pointer(pointer).and_then(Value::as_str) {
                let trimmed = key.trim();
                if !trimmed.is_empty() {
                    return Some(Zeroizing::new(trimmed.to_owned()));
                }
            }
        }
    }
    None
}

fn json_token_file(path: &Path, pointer: &str) -> Option<Zeroizing<String>> {
    let doc = read_json_auth_file(path)?;
    let tok = doc.pointer(pointer).and_then(Value::as_str)?.trim();
    if tok.is_empty() {
        None
    } else {
        Some(Zeroizing::new(tok.to_owned()))
    }
}

fn kilo_auth_key(home: &str, local_app_data: &str) -> Option<Zeroizing<String>> {
    let mut candidates = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            candidates.push(PathBuf::from(xdg).join("kilo/auth.json"));
        }
    }
    if !home.trim().is_empty() {
        candidates.push(Path::new(home).join(".local/share/kilo/auth.json"));
    }
    if !local_app_data.trim().is_empty() {
        candidates.push(Path::new(local_app_data).join("kilo/auth.json"));
    }
    for path in candidates {
        let Some(doc) = read_json_auth_file(&path) else {
            continue;
        };
        let entry = &doc["kilo"];
        let tok = match entry["type"].as_str() {
            Some("api") => entry["key"].as_str(),
            Some("oauth") => entry["access"].as_str(),
            _ => None,
        }
        .map(str::trim)
        .filter(|s| !s.is_empty());
        if let Some(tok) = tok {
            return Some(Zeroizing::new(tok.to_owned()));
        }
    }
    None
}

/// Canonical environment variable names searched per adapter on explicit client login.
pub fn adapter_env_keys(adapter: &str) -> Option<&'static [&'static str]> {
    Some(match adapter {
        "deepseek-api" => &["DEEPSEEK_API_KEY", "DEEPSEEK_KEY"],
        "opencode-go" => &["OPENCODE_API_KEY"],
        "zai-global" => &["Z_AI_API_KEY"],
        "zai-cn" => &[
            "BIGMODEL_API_KEY",
            "ZHIPU_API_KEY",
            "ZHIPUAI_API_KEY",
            "GLM_API_KEY",
        ],
        "copilot-api" => &["GITHUB_TOKEN", "GH_TOKEN"],
        "cline-api" => &["CLINEPASS_API_KEY", "CLINE_API_KEY"],
        "kimi-cli" => &["KIMI_API_KEY"],
        "kilo-api" => &["KILO_API_KEY", "KILOCODE_TOKEN", "KILOCODE_API_KEY"],
        _ => return None,
    })
}

/// Discovers a local environment or CLI-file credential for `adapter` on explicit client login.
pub fn discover_environment_key(adapter: &str) -> Result<Secret, AccountError> {
    let keys = adapter_env_keys(adapter).ok_or(AccountError::ClientCredentialMissing)?;
    if let Some(secret) = keys
        .iter()
        .filter_map(|name| std::env::var(name).ok().map(Zeroizing::new))
        .find_map(|credential| Secret::new(adapter, &credential, Value::Null, None).ok())
    {
        return Ok(secret);
    }
    let env = Environment::current();
    let file_candidate = match adapter {
        "deepseek-api" if !env.home.trim().is_empty() => {
            read_small_key_file(&Path::new(&env.home).join(".dsh/api-key"))
        }
        "opencode-go" => opencode_auth_key(&env.home, &env.local_app_data),
        "zai-cn" if !env.home.trim().is_empty() => [
            ".config/bigmodel/api_key",
            ".config/zhipu/api_key",
            ".bigmodel/api-key",
            ".zhipu/api-key",
        ]
        .into_iter()
        .find_map(|rel| read_small_key_file(&Path::new(&env.home).join(rel))),
        "kimi-cli" if !env.home.trim().is_empty() => json_token_file(
            &Path::new(&env.home).join(".kimi-code/credentials/kimi-code.json"),
            "/access_token",
        ),
        "cline-api" if !env.home.trim().is_empty() => {
            let p = Path::new(&env.home).join(".cline/data/settings/providers.json");
            json_token_file(&p, "/providers/cline/settings/auth/accessToken")
                .map(|tok| {
                    if tok.starts_with("workos:") {
                        tok
                    } else {
                        Zeroizing::new(format!("workos:{}", tok.as_str()))
                    }
                })
                .or_else(|| json_token_file(&p, "/providers/cline/settings/apiKey"))
        }
        "kilo-api" => kilo_auth_key(&env.home, &env.local_app_data),
        _ => None,
    };
    file_candidate
        .and_then(|credential| Secret::new(adapter, &credential, Value::Null, None).ok())
        .ok_or(AccountError::ClientCredentialMissing)
}
