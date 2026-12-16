use crate::{
    account_service::AccountError,
    agent_runtime::Environment,
    provider_context::cursor_subject,
    provider_vault::{decrypt_electron_safe_storage, Secret},
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use serde_json::{json, Value};
use std::{
    fs,
    io,
    path::{Path, PathBuf},
};
use usage_engine::{
    policy::Audit,
    sqlite_memory::read_item_table_value,
    time::{iso_from_ms, now_ms},
};
use zeroize::Zeroizing;

const MAX_DB_BYTES: u64 = 256 * 1024 * 1024;
const MAX_LOCAL_STATE_BYTES: u64 = 1024 * 1024;
const MAX_JWT_LEN: usize = 16_000;
const EXPIRY_CEILING_SECS: i64 = 8_640_000_000_000;
const SAFE_STORAGE_PREFIX: &str = "cursor-safe-storage:v1:";

fn reject_reparse_and_check(path: &Path, limit: u64, required: bool) -> io::Result<()> {
    for ancestor in path.ancestors().filter(|part| !part.as_os_str().is_empty()) {
        let meta = match fs::symlink_metadata(ancestor) {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        if meta.file_type().is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if !meta.is_file() || meta.len() > limit {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound && !required => Ok(()),
        Err(err) => Err(err),
    }
}

fn decode_raw_token(raw: &[u8]) -> Option<Zeroizing<String>> {
    let mut is_utf16_ascii = raw.len().is_multiple_of(2) && !raw.is_empty();
    if is_utf16_ascii {
        for pair in raw.chunks_exact(2) {
            if pair[0] == 0 || pair[0] >= 128 || pair[1] != 0 {
                is_utf16_ascii = false;
                break;
            }
        }
    }
    if is_utf16_ascii {
        let ascii: Vec<u8> = raw.chunks_exact(2).map(|pair| pair[0]).collect();
        let text = Zeroizing::new(String::from_utf8(ascii).ok()?);
        return Some(text);
    }
    let text = Zeroizing::new(std::str::from_utf8(raw).ok()?.to_owned());
    Some(text)
}

fn valid_jwt_shape(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > MAX_JWT_LEN {
        return false;
    }
    let mut parts = raw.split('.');
    let (Some(a), Some(b), Some(c), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    [a, b, c].into_iter().all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    })
}

fn valid_opaque_curs_token(raw: &str) -> bool {
    raw.starts_with("curs")
        && raw.len() > 4
        && raw[4..]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

pub fn cursor_credential(raw: &[u8], now: i64) -> Result<Secret, AccountError> {
    let token = decode_raw_token(raw).ok_or(AccountError::ClientCredentialMissing)?;
    if valid_opaque_curs_token(&token) {
        return Err(AccountError::CredentialUnsupported);
    }
    if !valid_jwt_shape(&token) {
        return Err(AccountError::ClientCredentialMissing);
    }
    let payload_b64 = token
        .split('.')
        .nth(1)
        .ok_or(AccountError::ClientCredentialMissing)?
        .trim_end_matches('=');
    let decoded = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(payload_b64)
            .map_err(|_| AccountError::ClientCredentialMissing)?,
    );
    let payload: Value = serde_json::from_slice(&decoded)
        .map_err(|_| AccountError::ClientCredentialMissing)?;
    let subject = payload["sub"]
        .as_str()
        .and_then(|sub| sub.rsplit('|').next())
        .ok_or(AccountError::ClientCredentialMissing)?;
    let context = json!({ "subject": subject });
    if cursor_subject(&context).is_none() {
        return Err(AccountError::ClientCredentialMissing);
    }
    let exp = payload["exp"]
        .as_i64()
        .filter(|exp| *exp > 0 && *exp <= EXPIRY_CEILING_SECS)
        .ok_or(AccountError::ClientCredentialMissing)?;
    let exp_ms = exp
        .checked_mul(1000)
        .ok_or(AccountError::ClientCredentialMissing)?;
    if exp_ms <= now.saturating_add(60_000) {
        return Err(AccountError::AuthRequired);
    }
    let credential = Zeroizing::new(format!("WorkosCursorSessionToken={subject}%3A%3A{}", token.as_str()));
    Secret::new(
        "cursor-web",
        &credential,
        json!({ "cursor": context }),
        Some(iso_from_ms(exp_ms)),
    )
    .map_err(|_| AccountError::ClientCredentialMissing)
}

fn decrypt_safe_storage_value(
    raw: &[u8],
    cursor_root: Option<&Path>,
) -> Result<Option<Zeroizing<Vec<u8>>>, AccountError> {
    let Some(encoded) = decode_raw_token(raw) else {
        return Ok(None);
    };
    let trimmed = encoded.trim();
    let Some(payload) = trimmed.strip_prefix(SAFE_STORAGE_PREFIX) else {
        return Ok(None);
    };
    let Some(cursor_root) = cursor_root else {
        return Err(AccountError::CredentialUnsupported);
    };
    let blob = Zeroizing::new(
        STANDARD
            .decode(payload.trim())
            .map_err(|_| AccountError::CredentialUnsupported)?,
    );
    if blob.starts_with(b"v10") {
        let local_state = cursor_root.join("Local State");
        reject_reparse_and_check(&local_state, MAX_LOCAL_STATE_BYTES, true)
            .map_err(|_| AccountError::CredentialUnsupported)?;
    }
    let plain = decrypt_electron_safe_storage(cursor_root, &blob)
        .map_err(|_| AccountError::CredentialUnsupported)?;
    Ok(Some(plain))
}

pub(crate) fn resolve_cursor_credential(
    raw: &[u8],
    cursor_root: Option<&Path>,
    now: i64,
) -> Result<Secret, AccountError> {
    if let Some(plain) = decrypt_safe_storage_value(raw, cursor_root)? {
        return cursor_credential(&plain, now);
    }
    cursor_credential(raw, now)
}

pub fn read_secret(canceled: impl Fn() -> bool) -> Result<Secret, AccountError> {
    if canceled() {
        return Err(AccountError::Canceled);
    }
    let env = Environment::current();
    if env.app_data.trim().is_empty() {
        return Err(AccountError::ClientCredentialMissing);
    }
    let cursor_root = PathBuf::from(&env.app_data).join("Cursor");
    let file = cursor_root
        .join("User")
        .join("globalStorage")
        .join("state.vscdb");
    let wal = PathBuf::from(format!("{}-wal", file.to_string_lossy()));
    reject_reparse_and_check(&file, MAX_DB_BYTES, true)
        .map_err(|_| AccountError::ClientCredentialMissing)?;
    reject_reparse_and_check(&wal, MAX_DB_BYTES, false)
        .map_err(|_| AccountError::ClientCredentialMissing)?;
    let path = file
        .to_str()
        .ok_or(AccountError::ClientCredentialMissing)?;
    let mut audit = Audit::new();
    let raw_bytes = read_item_table_value(path, &mut audit, "cursorAuth/accessToken")
        .ok()
        .flatten()
        .or_else(|| {
            read_item_table_value(path, &mut audit, "cursorAuth/cachedAccessToken")
                .ok()
                .flatten()
        })
        .ok_or(AccountError::ClientCredentialMissing)?;
    let raw = Zeroizing::new(raw_bytes);
    if canceled() {
        return Err(AccountError::Canceled);
    }
    resolve_cursor_credential(&raw, Some(&cursor_root), now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dpapi;
    use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};

    fn synthetic_jwt(sub: &str, exp: i64) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"sub":"{sub}","exp":{exp}}}"#).as_bytes());
        format!("{header}.{payload}.syntheticSignatureSegment")
    }

    #[test]
    fn decodes_utf8_and_utf16le_cursor_jwt_tokens_and_rejects_expired() {
        let now = 1_700_000_000_000_i64;
        let valid_exp = (now / 1000) + 3600;
        let jwt = synthetic_jwt("auth0|user_synthetic_42", valid_exp);
        let secret = cursor_credential(jwt.as_bytes(), now).expect("valid utf8 jwt");
        assert!(secret
            .credential
            .starts_with("WorkosCursorSessionToken=user_synthetic_42%3A%3A"));
        assert_eq!(secret.context["cursor"]["subject"], "user_synthetic_42");

        let utf16: Vec<u8> = jwt.bytes().flat_map(|b| [b, 0]).collect();
        let secret16 = cursor_credential(&utf16, now).expect("valid utf16le jwt");
        assert_eq!(secret16.credential.as_str(), secret.credential.as_str());

        let expired_jwt = synthetic_jwt("user_1", (now / 1000) + 10);
        assert!(matches!(
            cursor_credential(expired_jwt.as_bytes(), now),
            Err(AccountError::AuthRequired)
        ));

        assert!(matches!(
            cursor_credential(b"not-a-jwt", now),
            Err(AccountError::ClientCredentialMissing)
        ));
    }

    #[test]
    fn decrypts_cursor_safe_storage_v1_aes_gcm_payload_and_rejects_tampered() {
        let root = tempfile::tempdir().expect("tempdir");
        let aes_key = [0x42_u8; 32];
        let protected_key = dpapi::protect(&aes_key, &[]).expect("dpapi protect");
        let mut wire_key = b"DPAPI".to_vec();
        wire_key.extend_from_slice(&protected_key);
        let local_state = json!({
            "os_crypt": {
                "encrypted_key": STANDARD.encode(wire_key),
            }
        });
        fs::write(
            root.path().join("Local State"),
            serde_json::to_vec(&local_state).expect("json"),
        )
        .expect("write local state");

        let now = 1_700_000_000_000_i64;
        let valid_exp = (now / 1000) + 3600;
        let jwt = synthetic_jwt("auth0|user_synthetic_99", valid_exp);
        let nonce_bytes = [0x11_u8; 12];
        let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &aes_key).expect("aes key"));
        let mut encrypted = jwt.as_bytes().to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::empty(),
            &mut encrypted,
        )
        .expect("seal jwt");
        let mut blob = b"v10".to_vec();
        blob.extend_from_slice(&nonce_bytes);
        blob.extend_from_slice(&encrypted);
        let stored = format!("{SAFE_STORAGE_PREFIX}{}", STANDARD.encode(&blob));

        let secret =
            resolve_cursor_credential(stored.as_bytes(), Some(root.path()), now).expect("decrypt v1");
        assert!(secret
            .credential
            .starts_with("WorkosCursorSessionToken=user_synthetic_99%3A%3A"));
        assert_eq!(secret.context["cursor"]["subject"], "user_synthetic_99");

        // Corrupt ciphertext must fail cleanly with ClientCredentialMissing.
        let mut bad = stored.into_bytes();
        let last = bad.len() - 4;
        bad[last] ^= 1;
        assert!(matches!(
            resolve_cursor_credential(&bad, Some(root.path()), now),
            Err(AccountError::CredentialUnsupported)
        ));
    }
}
