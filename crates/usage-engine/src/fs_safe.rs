//! Canonical safe filesystem primitives shared across engines and desktop host.
//!
//! Enforces reparse-point / symlink rejection (including ancestors) on Windows
//! and Unix, bounded byte reads, and crash-safe atomic writes.

use serde::de::DeserializeOwned;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// Returns true iff `metadata` represents a regular, non-symlink, non-reparse file.
pub fn is_regular_metadata(metadata: &Metadata) -> bool {
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    true
}

/// Rejects any existing path component that is a symlink or Windows reparse point.
pub fn check_ancestors_no_reparse(path: &Path) -> io::Result<()> {
    for part in path.ancestors().filter(|part| !part.as_os_str().is_empty()) {
        let metadata = match fs::symlink_metadata(part) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if metadata.file_type().is_symlink() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
    }
    Ok(())
}

/// Opens a file read-only without following Windows reparse points on the leaf.
pub fn open_regular_read(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(path)
}

/// Safely reads at most `limit` bytes from a regular non-reparse file.
/// Returns `Ok(None)` when the file does not exist.
pub fn read_bounded_bytes(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    check_ancestors_no_reparse(path)?;
    let handle = match open_regular_read(path) {
        Ok(handle) => handle,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = handle.metadata()?;
    if !is_regular_metadata(&metadata) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if metadata.len() > limit as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    handle.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(bytes))
}

/// Convenience helper for host state files: reads a bounded JSON document safely,
/// returning `None` on missing, oversized, symlinked, or malformed files.
pub fn read_bounded_json<T: DeserializeOwned>(path: &Path, limit: usize) -> Option<T> {
    let bytes = read_bounded_bytes(path, limit).ok()??;
    serde_json::from_slice(&bytes).ok()
}

/// Writes `bytes` atomically using a sibling temporary file (`create_new`, `0o600` on Unix),
/// `sync_all`, and atomic rename, cleaning up the temporary file on error.
pub fn write_bytes_atomic(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let suffix: String = rand::random::<[u8; 6]>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut temporary = file.as_os_str().to_os_string();
    temporary.push(format!(".tmp-{suffix}"));
    let temporary = PathBuf::from(temporary);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut handle = options.open(&temporary)?;
    let result = (|| -> io::Result<()> {
        handle.write_all(bytes)?;
        handle.sync_all()?;
        drop(handle);
        fs::rename(&temporary, file)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
