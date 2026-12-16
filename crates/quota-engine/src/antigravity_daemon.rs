use crate::resource_contract::{instant, javascript_iso, project_resources, text as contract_text};
use reqwest::{header, Client};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime},
};

pub const SUMMARY_PATH: &str =
    "/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary";
pub const STATUS_PATH: &str = "/exa.language_server_pb.LanguageServerService/GetUserStatus";
const MAX_HUB_FILE_BYTES: u64 = 16 * 1024;
const MAX_RPC_BYTES: usize = 2 * 1024 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubPort {
    pub port: u16,
    pub tls: bool,
}

#[derive(Debug, Clone)]
pub struct HubConfig {
    pub pid: u32,
    pub ports: Vec<HubPort>,
    pub csrf_token: String,
    pub ls_version: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DaemonProbeResult {
    pub quota: Option<Value>,
    pub model_labels: BTreeMap<String, String>,
    pub pid: u32,
    pub port: u16,
    pub tls: bool,
    pub ls_version: Option<String>,
}

fn clean_text(value: &Value) -> Option<String> {
    contract_text(value).map(str::to_owned)
}

fn sanitize_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(100));
    let mut prev_dash = false;
    for ch in raw.chars() {
        if out.len() >= 100 {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-') {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    if out.is_empty() {
        "bucket".to_owned()
    } else {
        out
    }
}

fn is_hub_filename(name: &str) -> bool {
    name.strip_prefix("hub_")
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(windows)]
pub fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => {
                let mut code: u32 = 0;
                let ok = GetExitCodeProcess(handle, &mut code).is_ok();
                let _ = CloseHandle(handle);
                ok && code == STILL_ACTIVE
            }
            Err(err) => err.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }
}

#[cfg(not(windows))]
pub fn is_pid_alive(pid: u32) -> bool {
    pid > 0 && Path::new(&format!("/proc/{pid}")).exists()
}

pub fn discover_hub_configs(home: &Path, check_pid: impl Fn(u32) -> bool) -> Vec<HubConfig> {
    let dir = home.join(".gemini").join("antigravity").join("daemon");
    let Ok(dir_meta) = fs::symlink_metadata(&dir) else {
        return Vec::new();
    };
    if !dir_meta.is_dir() || dir_meta.file_type().is_symlink() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !is_hub_filename(name_str) {
            continue;
        }
        let full = entry.path();
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_HUB_FILE_BYTES {
            continue;
        }
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        files.push((full, mtime));
    }
    files.sort_by(|a, b| b.1.cmp(&a.1));
    let mut configs = Vec::new();
    for (full, _) in files {
        let Ok(raw) = fs::read_to_string(&full) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(pid) = parsed["pid"].as_u64().and_then(|v| u32::try_from(v).ok()).filter(|&v| v > 0) else {
            continue;
        };
        let Some(csrf_token) = parsed["csrfToken"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };
        let mut ports = Vec::new();
        if let Some(p) = parsed["httpsPort"].as_u64().and_then(|v| u16::try_from(v).ok()).filter(|&v| v > 0) {
            ports.push(HubPort { port: p, tls: true });
        }
        if let Some(p) = parsed["httpPort"].as_u64().and_then(|v| u16::try_from(v).ok()).filter(|&v| v > 0) {
            ports.push(HubPort { port: p, tls: false });
        }
        if ports.is_empty() || !check_pid(pid) {
            continue;
        }
        let ls_version = parsed["lsVersion"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        configs.push(HubConfig {
            pid,
            ports,
            csrf_token,
            ls_version,
        });
    }
    configs
}

async fn post_loopback(
    client: &Client,
    port: u16,
    tls: bool,
    path_name: &str,
    csrf_token: &str,
) -> Option<Value> {
    let scheme = if tls { "https" } else { "http" };
    let url = format!("{scheme}://127.0.0.1:{port}{path_name}");
    let mut response = client
        .post(url)
        .header(header::CONTENT_TYPE, "application/json")
        .header("Connect-Protocol-Version", "1")
        .header("X-Codeium-Csrf-Token", csrf_token)
        .body("{}")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > MAX_RPC_BYTES {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).ok()
}

#[derive(Clone)]
struct CachedDaemonTarget {
    home: PathBuf,
    pid: u32,
    port: u16,
    tls: bool,
    csrf_token: String,
    ls_version: Option<String>,
}

fn loopback_client() -> Option<&'static Client> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .no_proxy()
                .danger_accept_invalid_certs(true)
                .connect_timeout(Duration::from_millis(800))
                .pool_idle_timeout(Duration::from_secs(120))
                .timeout(DEFAULT_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()
        })
        .as_ref()
}

fn cached_target_slot() -> &'static Mutex<Option<CachedDaemonTarget>> {
    static TARGET: OnceLock<Mutex<Option<CachedDaemonTarget>>> = OnceLock::new();
    TARGET.get_or_init(|| Mutex::new(None))
}

async fn probe_port(
    client: &Client,
    pid: u32,
    port: u16,
    tls: bool,
    csrf_token: &str,
    ls_version: Option<String>,
    fetched_at: &Value,
) -> Option<DaemonProbeResult> {
    let (summary, status) = tokio::join!(
        post_loopback(client, port, tls, SUMMARY_PATH, csrf_token),
        post_loopback(client, port, tls, STATUS_PATH, csrf_token),
    );
    if summary.is_none() && status.is_none() {
        return None;
    }
    let summary_val = summary.unwrap_or(Value::Null);
    let status_val = status.unwrap_or(Value::Null);
    let (quota, model_labels) = build_daemon_quota(&summary_val, &status_val, fetched_at)?;
    if quota.is_some() || !model_labels.is_empty() {
        Some(DaemonProbeResult {
            quota,
            model_labels,
            pid,
            port,
            tls,
            ls_version,
        })
    } else {
        None
    }
}

pub async fn probe_local_daemon(home: &Path, fetched_at: &Value) -> Option<DaemonProbeResult> {
    let client = loopback_client()?;
    let cached = cached_target_slot()
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .filter(|target| target.home == home && is_pid_alive(target.pid));
    if let Some(target) = cached {
        if let Some(hit) = probe_port(
            client,
            target.pid,
            target.port,
            target.tls,
            &target.csrf_token,
            target.ls_version.clone(),
            fetched_at,
        )
        .await
        {
            return Some(hit);
        }
        if let Ok(mut guard) = cached_target_slot().lock() {
            if guard.as_ref().is_some_and(|cur| cur.pid == target.pid && cur.port == target.port) {
                *guard = None;
            }
        }
    }

    let configs = discover_hub_configs(home, is_pid_alive);
    if configs.is_empty() {
        return None;
    }
    let mut probes = tokio::task::JoinSet::new();
    for cfg in configs {
        for hp in cfg.ports {
            let client = client.clone();
            let csrf = cfg.csrf_token.clone();
            let ls_version = cfg.ls_version.clone();
            let fetched_at = fetched_at.clone();
            let pid = cfg.pid;
            probes.spawn(async move {
                let res =
                    probe_port(&client, pid, hp.port, hp.tls, &csrf, ls_version.clone(), &fetched_at)
                        .await;
                res.map(|hit| (hit, csrf))
            });
        }
    }
    while let Some(joined) = probes.join_next().await {
        if let Ok(Some((hit, csrf))) = joined {
            probes.abort_all();
            if let Ok(mut guard) = cached_target_slot().lock() {
                *guard = Some(CachedDaemonTarget {
                    home: home.to_path_buf(),
                    pid: hit.pid,
                    port: hit.port,
                    tls: hit.tls,
                    csrf_token: csrf,
                    ls_version: hit.ls_version.clone(),
                });
            }
            return Some(hit);
        }
    }
    None
}

const MIN_VALID_RESET_MS: i64 = 1_577_836_800_000; // 2020-01-01T00:00:00Z

fn normalize_reset(value: &Value, remaining_fraction: Option<f64>) -> Value {
    let parsed_ms = if let Some(n) = value.as_f64().filter(|v| v.is_finite() && *v > 0.0) {
        let ms = if n > 1e12 { n } else { n * 1000.0 };
        (ms >= MIN_VALID_RESET_MS as f64 && ms <= 8_640_000_000_000_000.0).then_some(ms as i64)
    } else if let Some(s) = value.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        usage_engine::time::parse_iso(s).filter(|ms| *ms >= MIN_VALID_RESET_MS)
    } else {
        None
    };
    let Some(ms) = parsed_ms else {
        return Value::Null;
    };
    if remaining_fraction.is_some_and(|f| f >= 0.999_999) && ms <= usage_engine::time::now_ms() {
        return Value::Null;
    }
    Value::String(javascript_iso(ms))
}

fn infer_duration_mins(raw_id: &str, label: &str) -> Option<u64> {
    let lower = format!("{} {}", raw_id.to_ascii_lowercase(), label.to_ascii_lowercase());
    if lower.contains("weekly") || lower.contains("week") || lower.contains("每周") || lower.contains("7d") {
        Some(10080)
    } else if lower.contains("5h") || lower.contains("5-hour") || lower.contains("5 小时") {
        Some(300)
    } else {
        None
    }
}

pub fn extract_model_labels(status_body: &Value) -> BTreeMap<String, String> {
    let mut labels = BTreeMap::new();
    let Some(configs) = status_body["userStatus"]["cascadeModelConfigData"]["clientModelConfigs"]
        .as_array()
    else {
        return labels;
    };
    for cfg in configs {
        let Some(label) = clean_text(&cfg["label"]) else {
            continue;
        };
        let raw_id = clean_text(&cfg["modelOrAlias"]["model"])
            .or_else(|| clean_text(&cfg["modelOrAlias"]["alias"]))
            .or_else(|| clean_text(&cfg["modelName"]));
        if let Some(id) = raw_id {
            labels.insert(id, label);
        }
    }
    labels
}

pub fn decode_summary_pools(summary_body: &Value) -> Vec<Value> {
    let groups = summary_body["response"]["groups"]
        .as_array()
        .or_else(|| summary_body["groups"].as_array());
    let Some(groups) = groups else {
        return Vec::new();
    };
    let mut pools = Vec::new();
    for group in groups {
        let Some(buckets) = group["buckets"].as_array() else {
            continue;
        };
        let group_name = clean_text(&group["displayName"])
            .or_else(|| clean_text(&group["name"]))
            .unwrap_or_else(|| "Antigravity".to_owned());
        let mut windows = Vec::new();
        let mut ids = Vec::new();
        let mut seen = BTreeSet::new();
        for bucket in buckets {
            let frac = bucket["remainingFraction"]
                .as_f64()
                .or_else(|| bucket["remaining"]["remainingFraction"].as_f64())
                .filter(|v| v.is_finite() && (0.0..=1.0).contains(v));
            let Some(frac) = frac else {
                continue;
            };
            let raw_id = clean_text(&bucket["bucketId"])
                .or_else(|| clean_text(&bucket["id"]))
                .or_else(|| clean_text(&bucket["displayName"]))
                .unwrap_or_else(|| "bucket".to_owned());
            let id = sanitize_id(&raw_id);
            if !seen.insert(id.clone()) {
                continue;
            }
            ids.push(id.clone());
            let reset = if !bucket["resetTime"].is_null() {
                normalize_reset(&bucket["resetTime"], Some(frac))
            } else {
                normalize_reset(&bucket["remaining"]["resetTime"], Some(frac))
            };
            let label = clean_text(&bucket["displayName"]).unwrap_or_else(|| raw_id.clone());
            let duration_mins = infer_duration_mins(&raw_id, &label);
            windows.push(json!({
                "id": id,
                "label": label,
                "unit": "percent",
                "role": "other",
                "cadence": "unknown",
                "durationMins": duration_mins,
                "usedPercent": ((1.0 - frac) * 100.0).clamp(0.0, 100.0),
                "resetsAt": reset,
                "requiresEntitlement": true,
            }));
        }
        if !windows.is_empty() {
            ids.sort();
            let digest = Sha256::digest(serde_json::to_string(&ids).unwrap_or_default().as_bytes());
            let hex: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
            pools.push(json!({
                "id": format!("daemon:{hex}"),
                "label": group_name,
                "scope": "account",
                "windows": windows,
                "balances": [],
            }));
        }
    }
    pools
}

pub fn decode_status_pools(status_body: &Value) -> Vec<Value> {
    let Some(configs) = status_body["userStatus"]["cascadeModelConfigData"]["clientModelConfigs"]
        .as_array()
    else {
        return Vec::new();
    };
    let mut windows = Vec::new();
    let mut seen = BTreeSet::new();
    for cfg in configs {
        let Some(label) = clean_text(&cfg["label"]).or_else(|| clean_text(&cfg["modelName"])) else {
            continue;
        };
        let Some(frac) = cfg["quotaInfo"]["remainingFraction"]
            .as_f64()
            .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
        else {
            continue;
        };
        let id = sanitize_id(
            clean_text(&cfg["modelOrAlias"]["model"])
                .as_deref()
                .unwrap_or(&label),
        );
        if !seen.insert(id.clone()) {
            continue;
        }
        windows.push(json!({
            "id": id,
            "label": label,
            "unit": "percent",
            "role": "other",
            "cadence": "unknown",
            "usedPercent": ((1.0 - frac) * 100.0).clamp(0.0, 100.0),
            "resetsAt": normalize_reset(&cfg["quotaInfo"]["resetTime"], Some(frac)),
            "requiresEntitlement": true,
        }));
    }
    if windows.is_empty() {
        Vec::new()
    } else {
        vec![json!({
            "id": "daemon:models",
            "label": "Antigravity 本地模型配额",
            "scope": "account",
            "windows": windows,
            "balances": [],
        })]
    }
}

pub fn build_daemon_quota(
    summary_body: &Value,
    status_body: &Value,
    fetched_at: &Value,
) -> Option<(Option<Value>, BTreeMap<String, String>)> {
    instant(fetched_at)?;
    let summary_pools = decode_summary_pools(summary_body);
    let pools = if summary_pools.is_empty() {
        decode_status_pools(status_body)
    } else {
        summary_pools
    };
    let labels = extract_model_labels(status_body);
    if pools.is_empty() {
        return Some((None, labels));
    }
    let plan = clean_text(&status_body["userStatus"]["userTier"]["name"])
        .or_else(|| clean_text(&status_body["planName"]))
        .or_else(|| clean_text(&status_body["userStatus"]["planName"]))
        .or_else(|| clean_text(&status_body["account_plan"]));
    let quota = project_resources(&json!({
        "schemaVersion": "AccountQuotaV2",
        "provider": "antigravity",
        "fetchedAt": fetched_at,
        "provenance": { "kind": "undocumented-api" },
        "entitlement": { "plan": plan, "state": "unknown", "observedAt": fetched_at },
        "pools": pools,
    }));
    Some((quota, labels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_summary_dedups_buckets_truncates_ids_and_extracts_labels() {
        let long_id = "x".repeat(140);
        let summary = json!({
            "response": {
                "groups": [{
                    "displayName": "Gemini Pro",
                    "buckets": [
                        {
                            "bucketId": long_id,
                            "displayName": "5h Window",
                            "remainingFraction": 0.75,
                            "resetTime": "2026-11-24T12:00:00Z"
                        },
                        {
                            "bucketId": "x".repeat(140),
                            "displayName": "5h Window dup",
                            "remainingFraction": 0.5,
                            "resetTime": "2026-11-24T12:00:00Z"
                        }
                    ]
                }]
            }
        });
        let status = json!({
            "userStatus": {
                "userTier": { "name": "Google AI Ultra" },
                "cascadeModelConfigData": {
                    "clientModelConfigs": [{
                        "label": "Gemini 3.8 Pro (High)",
                        "modelOrAlias": { "model": "MODEL_PLACEHOLDER_M99" },
                        "quotaInfo": { "remainingFraction": 0.8, "resetTime": "2026-11-24T12:00:00Z" }
                    }]
                }
            }
        });
        let (quota, labels) =
            build_daemon_quota(&summary, &status, &json!("2026-11-24T08:00:00.000Z")).unwrap();
        let quota = quota.expect("quota projected");
        assert_eq!(quota["provider"], "antigravity");
        assert_eq!(quota["entitlement"]["plan"], "Google AI Ultra");
        assert_eq!(quota["pools"][0]["windows"].as_array().unwrap().len(), 1);
        assert_eq!(quota["pools"][0]["windows"][0]["id"].as_str().unwrap().len(), 100);
        assert_eq!(quota["pools"][0]["windows"][0]["usedPercent"], 25.0);
        assert_eq!(
            labels.get("MODEL_PLACEHOLDER_M99").map(String::as_str),
            Some("Gemini 3.8 Pro (High)")
        );
    }

    #[test]
    fn discovers_hub_configs_and_skips_dead_or_oversized() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = dir.path().join(".gemini").join("antigravity").join("daemon");
        fs::create_dir_all(&daemon).unwrap();
        fs::write(
            daemon.join("hub_60001.json"),
            r#"{"pid":1234,"httpsPort":60002,"httpPort":60001,"lsVersion":"2.35.0","csrfToken":"tok_a"}"#,
        )
        .unwrap();
        fs::write(
            daemon.join("hub_60003.json"),
            r#"{"pid":9999,"httpsPort":60004,"httpPort":60003,"csrfToken":"tok_b"}"#,
        )
        .unwrap();
        fs::write(daemon.join("hub_99999.json"), "x".repeat(20_000)).unwrap();

        let found = discover_hub_configs(dir.path(), |pid| pid == 1234);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].pid, 1234);
        assert_eq!(found[0].ports.len(), 2);
        assert_eq!(found[0].ls_version.as_deref(), Some("2.35.0"));
    }
}
