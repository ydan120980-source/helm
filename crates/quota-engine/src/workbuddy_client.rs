use crate::{
    account_cache::read_bounded,
    account_service::AccountError,
    agent_install_windows::{app_paths, verify_publisher},
    agent_runtime::Environment,
    provider_context::workbuddy_account,
    provider_vault::Secret,
    windows_job::{JobError, JobProcess, StartOptions},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, UNIX_EPOCH},
};
use usage_engine::time::{iso_from_ms, now_ms};
use zeroize::Zeroizing;

const MAX_INFO_BYTES: usize = 256 * 1024;
const MAX_KEY_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_CIPHERTEXT_BYTES: usize = 16 * 1024;
const EXPIRY_CEILING_MS: i64 = 8_640_000_000_000_000;
const KEY_SOURCE: &str =
    "try{process.stdout.write(process._linkedBinding('electron_browser_workbuddy_storage').loggerGet())}catch{process.exitCode=3}";

fn safe_visible(value: &str) -> bool {
    (1..=16_384).contains(&value.len()) && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    key_id: String,
    suite: u32,
    nonce: String,
    auth_tag: String,
    ciphertext: String,
}

fn push_len_prefixed(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

pub fn decrypt_envelope(field: &Value, key_payload: &str) -> Result<Zeroizing<String>, AccountError> {
    if field["$wbEncrypted"] != 1 || key_payload.len() > MAX_KEY_OUTPUT_BYTES {
        return Err(AccountError::ClientEncrypted);
    }
    let envelope_b64 = field["envelope"]
        .as_str()
        .filter(|s| s.len() <= 65_536)
        .ok_or(AccountError::ClientEncrypted)?;
    let key_doc: Value =
        serde_json::from_str(key_payload).map_err(|_| AccountError::ClientEncrypted)?;
    let at_rest = key_doc["atRestSecretKey"]
        .as_str()
        .filter(|s| safe_visible(s))
        .ok_or(AccountError::ClientEncrypted)?;
    let envelope_bytes = STANDARD
        .decode(envelope_b64)
        .map_err(|_| AccountError::ClientEncrypted)?;
    let envelope: Envelope =
        serde_json::from_slice(&envelope_bytes).map_err(|_| AccountError::ClientEncrypted)?;
    if envelope.key_id.len() != 16
        || !envelope
            .key_id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        || envelope.suite > 255
    {
        return Err(AccountError::ClientEncrypted);
    }
    let key_digest: Zeroizing<[u8; 32]> =
        Zeroizing::new(Sha256::digest(at_rest.as_bytes()).into());
    let key_id_hash = Sha256::digest(&*key_digest);
    let expected_key_id: String = key_id_hash[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if expected_key_id != envelope.key_id {
        return Err(AccountError::ClientEncrypted);
    }

    let nonce_bytes = STANDARD
        .decode(&envelope.nonce)
        .map_err(|_| AccountError::ClientEncrypted)?;
    let tag_bytes = STANDARD
        .decode(&envelope.auth_tag)
        .map_err(|_| AccountError::ClientEncrypted)?;
    let ciphertext = STANDARD
        .decode(&envelope.ciphertext)
        .map_err(|_| AccountError::ClientEncrypted)?;
    if nonce_bytes.len() != 12
        || tag_bytes.len() != 16
        || ciphertext.is_empty()
        || ciphertext.len() > MAX_CIPHERTEXT_BYTES
    {
        return Err(AccountError::ClientEncrypted);
    }

    let mut aad = Vec::with_capacity(64);
    aad.extend_from_slice(b"WB-AAD\0");
    aad.push(1);
    push_len_prefixed(&mut aad, b"WBEV1");
    push_len_prefixed(&mut aad, b"sym-v1");
    aad.extend_from_slice(&envelope.suite.to_be_bytes());
    push_len_prefixed(&mut aad, envelope.key_id.as_bytes());
    aad.extend_from_slice(&[2, 0, 0]);

    let unbound = UnboundKey::new(&AES_256_GCM, &*key_digest)
        .map_err(|_| AccountError::ClientEncrypted)?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::try_assume_unique_for_key(&nonce_bytes)
        .map_err(|_| AccountError::ClientEncrypted)?;
    let mut in_out = Zeroizing::new(Vec::with_capacity(ciphertext.len() + tag_bytes.len()));
    in_out.extend_from_slice(&ciphertext);
    in_out.extend_from_slice(&tag_bytes);
    let plaintext = key
        .open_in_place(nonce, Aad::from(&aad), &mut in_out)
        .map_err(|_| AccountError::ClientEncrypted)?;
    let token = std::str::from_utf8(plaintext)
        .map_err(|_| AccountError::ClientEncrypted)?
        .to_owned();
    Ok(Zeroizing::new(token))
}

fn uninstall_workbuddy_paths() -> Vec<PathBuf> {
    use windows::{
        core::{w, PCWSTR},
        Win32::System::Registry::{
            RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
            HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ,
        },
    };
    let mut paths = Vec::new();
    let roots = [
        (
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        ),
        (
            HKEY_LOCAL_MACHINE,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        ),
        (
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        ),
    ];

    fn read_sz(key: HKEY, name: PCWSTR) -> Option<String> {
        let mut bytes = 0u32;
        let status = unsafe { RegGetValueW(key, PCWSTR::null(), name, RRF_RT_REG_SZ, None, None, Some(&mut bytes)) };
        if status.0 != 0 || !(2..=64 * 1024).contains(&bytes) {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        let status = unsafe {
            RegGetValueW(
                key,
                PCWSTR::null(),
                name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status.0 != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16(&buf[..len]).ok()
    }

    for (hive, subkey) in roots {
        let mut parent = HKEY::default();
        if unsafe { RegOpenKeyExW(hive, subkey, Some(0), KEY_READ, &mut parent) }.is_err() {
            continue;
        }
        for index in 0..512u32 {
            let mut name_buf = [0u16; 260];
            let mut name_len = name_buf.len() as u32;
            let enum_res = unsafe {
                RegEnumKeyExW(
                    parent,
                    index,
                    Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                    &mut name_len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if enum_res.is_err() {
                break;
            }
            let mut child = HKEY::default();
            if unsafe {
                RegOpenKeyExW(
                    parent,
                    PCWSTR(name_buf.as_ptr()),
                    Some(0),
                    KEY_READ,
                    &mut child,
                )
            }
            .is_err()
            {
                continue;
            }
            if let Some(display_name) = read_sz(child, w!("DisplayName")) {
                let lower = display_name.to_ascii_lowercase();
                if lower.starts_with("workbuddy") {
                    if let Some(loc) = read_sz(child, w!("InstallLocation")) {
                        let trimmed = loc.trim().trim_matches('"');
                        if !trimmed.is_empty() {
                            paths.push(Path::new(trimmed).join("WorkBuddy.exe"));
                        }
                    }
                    if let Some(icon) = read_sz(child, w!("DisplayIcon")) {
                        let base = icon
                            .rsplit_once(',')
                            .map_or(icon.as_str(), |(left, right)| {
                                if right.trim().bytes().all(|b| b.is_ascii_digit()) {
                                    left
                                } else {
                                    icon.as_str()
                                }
                            })
                            .trim()
                            .trim_matches('"');
                        if !base.is_empty() {
                            paths.push(PathBuf::from(base));
                        }
                    }
                }
            }
            unsafe {
                let _ = RegCloseKey(child);
            }
        }
        unsafe {
            let _ = RegCloseKey(parent);
        }
    }
    paths
}

fn candidate_executables(env: &Environment) -> Vec<PathBuf> {
    let mut raw = Vec::new();
    for root in [&env.local_app_data, &env.program_files, &env.program_files_x86] {
        if root.trim().is_empty() {
            continue;
        }
        raw.push(Path::new(root).join("WorkBuddy").join("WorkBuddy.exe"));
    }
    if !env.local_app_data.trim().is_empty() {
        raw.push(
            Path::new(&env.local_app_data)
                .join("Programs")
                .join("WorkBuddy")
                .join("WorkBuddy.exe"),
        );
    }
    raw.extend(app_paths("WorkBuddy.exe"));
    raw.extend(uninstall_workbuddy_paths());

    let mut seen = HashSet::new();
    let mut filtered = Vec::new();
    for path in raw {
        if !path.is_absolute()
            || !path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("WorkBuddy.exe"))
        {
            continue;
        }
        let key = path.to_string_lossy().to_ascii_lowercase();
        if seen.insert(key) && fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
            filtered.push(path);
            if filtered.len() >= 16 {
                break;
            }
        }
    }
    filtered
}

struct CachedWorkbuddyKeys {
    stamps: Vec<(PathBuf, u64, u128)>,
    payloads: Vec<Zeroizing<String>>,
}

fn workbuddy_key_cache() -> &'static Mutex<Option<CachedWorkbuddyKeys>> {
    static CACHE: OnceLock<Mutex<Option<CachedWorkbuddyKeys>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn executable_stamps(paths: &[PathBuf]) -> Vec<(PathBuf, u64, u128)> {
    paths
        .iter()
        .filter_map(|path| {
            let meta = fs::symlink_metadata(path).ok()?;
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            Some((path.clone(), meta.len(), mtime))
        })
        .collect()
}

fn read_at_rest_key_payloads(
    env: &Environment,
    canceled: &impl Fn() -> bool,
    force_refresh: bool,
) -> Result<(Vec<Zeroizing<String>>, bool), AccountError> {
    let candidates = candidate_executables(env);
    let stamps = executable_stamps(&candidates);
    if !force_refresh && !stamps.is_empty() {
        if let Ok(guard) = workbuddy_key_cache().lock() {
            if let Some(cached) = guard.as_ref() {
                if cached.stamps == stamps && !cached.payloads.is_empty() {
                    return Ok((cached.payloads.clone(), true));
                }
            }
        }
    }

    let mut job_env = BTreeMap::<OsString, OsString>::new();
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            job_env.insert(OsString::from(key), value);
        }
    }
    for (key, value) in [
        ("USERPROFILE", env.home.as_str()),
        ("HOME", env.home.as_str()),
        ("APPDATA", env.app_data.as_str()),
        ("LOCALAPPDATA", env.local_app_data.as_str()),
    ] {
        if !value.trim().is_empty() {
            job_env.insert(OsString::from(key), OsString::from(value));
        }
    }
    job_env.insert(OsString::from("ELECTRON_RUN_AS_NODE"), OsString::from("1"));

    let cwd = PathBuf::from(&env.home);
    let args = [OsString::from("-e"), OsString::from(KEY_SOURCE)];
    let mut payloads = Vec::new();
    for executable in candidates {
        if canceled() {
            return Err(AccountError::Canceled);
        }
        let Ok(pin) = verify_publisher(&executable, &["Tencent", "腾讯"]) else {
            continue;
        };
        let output = match JobProcess::run(
            &pin,
            StartOptions {
                cwd: &cwd,
                arguments: &args,
                environment: &job_env,
            },
            Duration::from_secs(30),
            MAX_KEY_OUTPUT_BYTES,
            canceled,
        ) {
            Ok(output) => output,
            Err(JobError::Canceled) => return Err(AccountError::Canceled),
            Err(_) => continue,
        };
        if output.code == 0 {
            if let Ok(text) = String::from_utf8(output.stdout) {
                let text = Zeroizing::new(text);
                if serde_json::from_str::<Value>(&text).is_ok() {
                    payloads.push(text);
                }
            }
        }
    }
    if payloads.is_empty() {
        return Err(AccountError::ClientEncrypted);
    }
    if let Ok(mut guard) = workbuddy_key_cache().lock() {
        *guard = Some(CachedWorkbuddyKeys {
            stamps,
            payloads: payloads.clone(),
        });
    }
    Ok((payloads, false))
}

pub fn parse_info_and_credential(
    bytes: &[u8],
    payload_lookup: &mut dyn FnMut() -> Result<Vec<Zeroizing<String>>, AccountError>,
    now: i64,
) -> Result<Secret, AccountError> {
    let document: Value =
        serde_json::from_slice(bytes).map_err(|_| AccountError::ClientCredentialMissing)?;
    let auth = document["auth"]
        .as_object()
        .ok_or(AccountError::ClientCredentialMissing)?;
    if let Some(domain) = auth.get("domain").and_then(Value::as_str) {
        if domain.to_ascii_lowercase().contains("workbuddy.ai") {
            return Err(AccountError::ClientRegionUnsupported);
        }
    }
    let account = document.get("account").and_then(Value::as_object);
    let uid = account
        .and_then(|map| map.get("uid").or_else(|| map.get("uin")))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let domain = auth
        .get("domain")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut context = json!({ "uid": uid, "domain": domain });
    if let Some(enterprise_id) = account.and_then(|map| map.get("enterpriseId")).and_then(Value::as_str) {
        if !enterprise_id.is_empty() {
            context["enterpriseId"] = json!(enterprise_id);
        }
    }
    if workbuddy_account(&context).is_none() {
        return Err(AccountError::ClientCredentialMissing);
    }

    let token = match auth.get("accessToken") {
        Some(Value::String(raw)) => Zeroizing::new(raw.clone()),
        Some(field @ Value::Object(_)) => {
            let payloads = payload_lookup()?;
            let mut decrypted = None;
            for payload in &payloads {
                if let Ok(token) = decrypt_envelope(field, payload) {
                    decrypted = Some(token);
                    break;
                }
            }
            decrypted.ok_or(AccountError::ClientEncrypted)?
        }
        _ => return Err(AccountError::ClientCredentialMissing),
    };
    if !safe_visible(&token) || token.len() < 8 {
        return Err(AccountError::ClientCredentialMissing);
    }

    let expires_at = match auth.get("expiresAt").and_then(Value::as_f64) {
        Some(raw) if raw > 0.0 => {
            let ms = if raw < 1e12 { raw * 1000.0 } else { raw };
            if !ms.is_finite() || ms > EXPIRY_CEILING_MS as f64 || (ms as i64) <= now.saturating_add(30_000) {
                return Err(AccountError::AuthRequired);
            }
            Some(iso_from_ms(ms as i64))
        }
        _ => None,
    };

    Secret::new(
        "workbuddy-desktop",
        &token,
        json!({ "desktop": context }),
        expires_at,
    )
    .map_err(|_| AccountError::ClientCredentialMissing)
}

pub fn read_secret(canceled: impl Fn() -> bool) -> Result<Secret, AccountError> {
    if canceled() {
        return Err(AccountError::Canceled);
    }
    let env = Environment::current();
    let mut candidates = Vec::new();
    for root in [&env.local_app_data, &env.app_data] {
        if !root.trim().is_empty() {
            let candidate = Path::new(root)
                .join("CodeBuddyExtension")
                .join("Data")
                .join("Public")
                .join("auth")
                .join("workbuddy-desktop.info");
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    if !env.home.trim().is_empty() {
        let home_candidate = Path::new(&env.home)
            .join(".workbuddy")
            .join("auth")
            .join("workbuddy-desktop.info");
        if !candidates.contains(&home_candidate) {
            candidates.push(home_candidate);
        }
    }
    let mut existing: Vec<(std::time::SystemTime, PathBuf)> = candidates
        .into_iter()
        .filter_map(|candidate| {
            let meta = fs::symlink_metadata(&candidate).ok()?;
            if !meta.is_file() {
                return None;
            }
            let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
            Some((modified, candidate))
        })
        .collect();
    existing.sort_by(|a, b| b.0.cmp(&a.0));
    let mut last_error = AccountError::ClientCredentialMissing;
    let mut payloads: Option<(Vec<Zeroizing<String>>, bool)> = None;
    for (_, candidate) in existing {
        let bytes = match read_bounded(&candidate, MAX_INFO_BYTES) {
            Ok(Some(bytes)) => Zeroizing::new(bytes),
            Ok(None) => continue,
            Err(_) => {
                last_error = AccountError::ClientCredentialMissing;
                continue;
            }
        };
        let mut used_cached_payloads = false;
        let first_try = parse_info_and_credential(
            &bytes,
            &mut || {
                if let Some((cached, from_cache)) = &payloads {
                    used_cached_payloads = *from_cache;
                    return Ok(cached.clone());
                }
                let (loaded, from_cache) = read_at_rest_key_payloads(&env, &canceled, false)?;
                used_cached_payloads = from_cache;
                payloads = Some((loaded.clone(), from_cache));
                Ok(loaded)
            },
            now_ms(),
        );
        match first_try {
            Ok(secret) => return Ok(secret),
            Err(AccountError::ClientEncrypted) if used_cached_payloads => {
                if let Ok(mut guard) = workbuddy_key_cache().lock() {
                    *guard = None;
                }
                payloads = None;
                match parse_info_and_credential(
                    &bytes,
                    &mut || {
                        let (loaded, _) = read_at_rest_key_payloads(&env, &canceled, true)?;
                        payloads = Some((loaded.clone(), false));
                        Ok(loaded)
                    },
                    now_ms(),
                ) {
                    Ok(secret) => return Ok(secret),
                    Err(error) => last_error = error,
                }
            }
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::aead::{LessSafeKey, UnboundKey, AES_256_GCM};

    #[test]
    fn parses_plaintext_and_rejects_international_region_or_expired() {
        let now = 1_700_000_000_000_i64;
        let doc = json!({
            "auth": {
                "accessToken": "synthetic_workbuddy_desktop_token",
                "domain": "www.codebuddy.cn",
                "expiresAt": (now / 1000) + 3600
            },
            "account": {
                "uid": "synthetic_uid_42"
            }
        });
        let secret = parse_info_and_credential(
            doc.to_string().as_bytes(),
            &mut || Ok(Vec::new()),
            now,
        )
        .expect("plaintext desktop secret");
        assert_eq!(secret.credential.as_str(), "synthetic_workbuddy_desktop_token");
        assert_eq!(secret.context["desktop"]["domain"], "www.codebuddy.cn");

        let intl = json!({
            "auth": { "accessToken": "synthetic_token", "domain": "api.workbuddy.ai" },
            "account": { "uid": "u1" }
        });
        assert!(matches!(
            parse_info_and_credential(intl.to_string().as_bytes(), &mut || Ok(Vec::new()), now),
            Err(AccountError::ClientRegionUnsupported)
        ));
    }

    #[test]
    fn decrypts_synthetic_wbev1_aes_gcm_envelope() {
        let secret_text = "synthetic-at-rest-secret";
        let key_bytes: [u8; 32] = Sha256::digest(secret_text.as_bytes()).into();
        let key_id: String = Sha256::digest(key_bytes)[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let nonce_bytes = [7u8; 12];
        let suite = 1u32;

        let mut aad = Vec::new();
        aad.extend_from_slice(b"WB-AAD\0");
        aad.push(1);
        push_len_prefixed(&mut aad, b"WBEV1");
        push_len_prefixed(&mut aad, b"sym-v1");
        aad.extend_from_slice(&suite.to_be_bytes());
        push_len_prefixed(&mut aad, key_id.as_bytes());
        aad.extend_from_slice(&[2, 0, 0]);

        let mut buf = b"synthetic_decrypted_token".to_vec();
        let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key_bytes).unwrap());
        let tag = key
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(&aad),
                &mut buf,
            )
            .unwrap();
        let envelope = json!({
            "keyId": key_id,
            "suite": suite,
            "nonce": STANDARD.encode(nonce_bytes),
            "authTag": STANDARD.encode(tag.as_ref()),
            "ciphertext": STANDARD.encode(&buf)
        });
        let doc = json!({
            "auth": {
                "accessToken": {
                    "$wbEncrypted": 1,
                    "envelope": STANDARD.encode(envelope.to_string().as_bytes())
                },
                "domain": "www.workbuddy.cn"
            },
            "account": { "uid": "synthetic_uid" }
        });
        let payload = json!({ "atRestSecretKey": secret_text }).to_string();
        let parsed = parse_info_and_credential(
            doc.to_string().as_bytes(),
            &mut || Ok(vec![Zeroizing::new(payload.clone())]),
            1_700_000_000_000,
        )
        .expect("decrypted envelope");
        assert_eq!(parsed.credential.as_str(), "synthetic_decrypted_token");
    }
}
