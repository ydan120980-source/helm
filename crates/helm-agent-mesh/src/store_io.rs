//! Shared cross-process locked, bounded, crash-safe JSON persistence and Windows-safe
//! filename/segment validation for `helm-agent-mesh`.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MAX_MESH_JSON_BYTES: usize = 4 * 1024 * 1024;
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Safely truncates `s` to at most `max_bytes` on a UTF-8 char boundary.
pub fn clamp_str(s: String, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = s[..end].to_owned();
    out.push('…');
    out
}

/// Returns true if the base filename (before any `.` extension) is a reserved Windows device name.
pub fn is_windows_reserved_name(raw: &str) -> bool {
    let trimmed = raw.trim().trim_end_matches('.');
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM0"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT0"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Validates a path segment (directory or filename stem) used directly under `mesh/`.
/// Rejects `.`, `..`, leading/trailing dots, path separators, Windows reserved device names,
/// and optionally internal `mesh/` namespace directories (`workspace`, `config-backups`, `quarantine`).
pub fn validate_safe_segment(raw: &str, reject_reserved_dirs: bool) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 80
        || trimmed == "."
        || trimmed == ".."
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
        || trimmed.contains("..")
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        || is_windows_reserved_name(trimmed)
    {
        return Err("MESH_ID_INVALID".to_owned());
    }
    if reject_reserved_dirs {
        let lower = trimmed.to_ascii_lowercase();
        if matches!(lower.as_str(), "workspace" | "config-backups" | "quarantine") {
            return Err("MESH_ID_RESERVED".to_owned());
        }
    }
    Ok(trimmed.to_owned())
}

/// Maps any project/file key into a collision-resistant, Windows-safe filename stem.
pub fn sanitize_safe_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if out.len() >= 48 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let lower = out.to_ascii_lowercase();
    let needs_prefix = out.is_empty()
        || is_windows_reserved_name(&out)
        || matches!(lower.as_str(), "workspace" | "config-backups" | "quarantine");
    if out != raw || needs_prefix {
        let mut h = DefaultHasher::new();
        raw.hash(&mut h);
        let hash = (h.finish() & 0xffff_ffff) as u32;
        if needs_prefix {
            let safe_body = if out.is_empty() { "item" } else { out.as_str() };
            return format!("k-{safe_body}-{hash:08x}");
        }
        return format!("{out}-{hash:08x}");
    }
    out
}

fn lock_file_for(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".lock");
    PathBuf::from(os)
}

/// Acquires an exclusive cross-process OS lock on a sibling `.lock` file while executing `f`.
pub fn with_file_lock<T>(target: &Path, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|_| "MESH_DIR_FAILED".to_owned())?;
    }
    let lock_path = lock_file_for(target);
    let lock_file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|_| "MESH_LOCK_OPEN_FAILED".to_owned())?;
    lock_file
        .lock()
        .map_err(|_| "MESH_LOCK_ACQUIRE_FAILED".to_owned())?;
    let res = f();
    drop(lock_file);
    res
}

/// Writes `bytes` atomically using a unique sibling temporary file (`create_new`), `sync_all`,
/// and bounded rename retries on Windows without ever removing the destination file first.
pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "MESH_DIR_FAILED".to_owned())?;
    }
    let pid = std::process::id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(format!(".tmp.{pid}.{seq}"));
    let tmp = PathBuf::from(tmp_os);

    let write_res = (|| -> Result<(), String> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut handle = opts.open(&tmp).map_err(|_| "MESH_WRITE_FAILED".to_owned())?;
        handle
            .write_all(bytes)
            .map_err(|_| "MESH_WRITE_FAILED".to_owned())?;
        handle
            .sync_all()
            .map_err(|_| "MESH_SYNC_FAILED".to_owned())?;
        drop(handle);

        #[cfg(windows)]
        {
            for attempt in 0..6u64 {
                match fs::rename(&tmp, path) {
                    Ok(()) => return Ok(()),
                    Err(err)
                        if matches!(err.raw_os_error(), Some(5 | 32 | 33)) && attempt < 5 =>
                    {
                        std::thread::sleep(Duration::from_millis(12 * (attempt + 1)));
                    }
                    Err(_) => return Err("MESH_RENAME_FAILED".to_owned()),
                }
            }
            Err("MESH_RENAME_FAILED".to_owned())
        }
        #[cfg(not(windows))]
        {
            fs::rename(&tmp, path).map_err(|_| "MESH_RENAME_FAILED".to_owned())
        }
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_res
}

pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| "MESH_ENCODE_FAILED".to_owned())?;
    write_bytes_atomic(path, &bytes)
}

fn quarantine_corrupt_file(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let qdir = parent.join("quarantine");
    if fs::create_dir_all(&qdir).is_err() {
        return false;
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("mesh");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dest = qdir.join(format!("{stem}-{ts}-{seq}.corrupt.json"));
    fs::rename(path, dest).is_ok()
}

/// Reads bounded JSON (`<= max_bytes`, non-symlink).
/// - Missing file -> `Ok(None)`
/// - Corrupt JSON -> atomically moves corrupt file into sibling `quarantine/` if `quarantine_on_corrupt`,
///   returning `Ok(None)` if quarantined (or `Err` if quarantine failed).
/// - Transient I/O or oversized file -> returns `Err` without destroying the file.
pub fn read_json_bounded<T: DeserializeOwned>(
    path: &Path,
    max_bytes: usize,
    quarantine_on_corrupt: bool,
) -> Result<Option<T>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("MESH_READ_FAILED".to_owned()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("MESH_FILE_INVALID".to_owned());
    }
    if meta.len() > max_bytes as u64 {
        return Err("MESH_FILE_TOO_LARGE".to_owned());
    }
    let file = File::open(path).map_err(|_| "MESH_READ_FAILED".to_owned())?;
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "MESH_READ_FAILED".to_owned())?;
    if bytes.len() > max_bytes {
        return Err("MESH_FILE_TOO_LARGE".to_owned());
    }
    match serde_json::from_slice::<T>(&bytes) {
        Ok(val) => Ok(Some(val)),
        Err(_) => {
            if quarantine_on_corrupt && quarantine_corrupt_file(path) {
                Ok(None)
            } else {
                Err("MESH_JSON_CORRUPT".to_owned())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn rejects_windows_reserved_names_and_dot_segments() {
        assert!(is_windows_reserved_name("CON"));
        assert!(is_windows_reserved_name("nul.json"));
        assert!(is_windows_reserved_name("com1"));
        assert!(is_windows_reserved_name("LPT9.md"));
        assert!(!is_windows_reserved_name("console"));

        assert!(validate_safe_segment(".", true).is_err());
        assert!(validate_safe_segment("..", true).is_err());
        assert!(validate_safe_segment("CON", true).is_err());
        assert!(validate_safe_segment("workspace", true).is_err());
        assert!(validate_safe_segment("quarantine", true).is_err());
        assert!(validate_safe_segment("proj-123", true).is_ok());

        let con_key = sanitize_safe_key("CON");
        assert!(con_key.starts_with("k-CON-"));
        assert!(!is_windows_reserved_name(&con_key));
    }

    #[test]
    fn quarantines_corrupt_json_instead_of_silently_destroying_bytes() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("state.json");
        fs::write(&file, b"{corrupt json").unwrap();

        let loaded: Option<serde_json::Value> =
            read_json_bounded(&file, MAX_MESH_JSON_BYTES, true).unwrap();
        assert!(loaded.is_none());
        assert!(!file.exists());
        let qdir = dir.path().join("quarantine");
        let entries: Vec<_> = fs::read_dir(&qdir).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1);
    }
}
