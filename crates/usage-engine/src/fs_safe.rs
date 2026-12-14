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
// Windows reparse tags for symbolic links and directory junctions (dangerous link redirects).
// Cloud Files (OneDrive Known Folder Move / IO_REPARSE_TAG_CLOUD*) and dedup tags are NOT links.
#[cfg(windows)]
const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
#[cfg(windows)]
const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

#[cfg(windows)]
fn is_link_reparse_point(path: &Path) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FindClose, FindFirstFileW, WIN32_FIND_DATAW,
    };
    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let handle = unsafe { FindFirstFileW(wide.as_ptr(), &mut data) };
    if handle == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
        // Fail closed if we cannot inspect the reparse tag.
        return true;
    }
    unsafe {
        FindClose(handle);
    }
    let tag = data.dwReserved0;
    // Reject symlinks, junctions/mount points, and any unknown non-cloud reparse tags.
    // Allow OneDrive / Windows Cloud Files placeholders (0x9000_001A, 0x9000_101A..0x9000_F01A)
    // and NTFS dedup / AppExecLink? No, reject AppExecLink; allow only Cloud Files (low 12 bits == 0x01A & high byte 0x90).
    if tag == IO_REPARSE_TAG_SYMLINK || tag == IO_REPARSE_TAG_MOUNT_POINT {
        return true;
    }
    let is_cloud_placeholder = (tag & 0xFFFF_0FFF) == 0x9000_001A;
    !is_cloud_placeholder
}

/// Returns true when `path` resides on a Windows UNC share or mapped network drive (`DRIVE_REMOTE`),
/// where SQLite WAL shared-memory (`-shm`) files are unsafe and prone to corruption.
pub fn is_remote_or_network_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\?\UNC\") || raw.starts_with(r"\\?\unc\") {
        return true;
    }
    let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if clean.starts_with(r"\\") || clean.starts_with("//") {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_REMOTE: u32 = 4;
        let bytes = clean.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let root = format!("{}:\\", bytes[0] as char);
            let wide: Vec<u16> = std::ffi::OsStr::new(&root)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
            if kind == DRIVE_REMOTE {
                return true;
            }
        }
    }
    false
}

/// Selects the safest SQLite journal mode for `path`: `DELETE` on SMB/mapped network drives
/// (avoiding cross-SMB `-shm` corruption) and `WAL` on local fixed storage.
pub fn sqlite_journal_mode_for_path(path: &Path) -> &'static str {
    if is_remote_or_network_path(path) {
        "DELETE"
    } else {
        "WAL"
    }
}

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

/// Rejects any existing path component that is a symlink or dangerous Windows link reparse point,
/// while permitting OneDrive / Windows Cloud Files placeholders on ancestor directories.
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
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                && is_link_reparse_point(part)
            {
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
        #[cfg(windows)]
        {
            let mut last_err = None;
            for attempt in 0..5u64 {
                match fs::rename(&temporary, file) {
                    Ok(()) => return Ok(()),
                    Err(err)
                        if matches!(err.raw_os_error(), Some(5 | 32 | 33)) && attempt < 4 =>
                    {
                        last_err = Some(err);
                        std::thread::sleep(std::time::Duration::from_millis(12 * (attempt + 1)));
                    }
                    Err(err) => return Err(err),
                }
            }
            return Err(last_err.unwrap_or_else(|| io::Error::other("ATOMIC_RENAME_FAILED")));
        }
        #[cfg(not(windows))]
        fs::rename(&temporary, file)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pathx;

    #[test]
    fn remote_and_unc_paths_select_delete_journal_mode() {
        assert!(is_remote_or_network_path(Path::new(r"\\fileserver\share\helm.db")));
        assert!(is_remote_or_network_path(Path::new(r"\\?\UNC\fileserver\share\helm.db")));
        assert_eq!(sqlite_journal_mode_for_path(Path::new(r"\\fileserver\share\helm.db")), "DELETE");
        assert_eq!(sqlite_journal_mode_for_path(Path::new(r"C:\Users\demo\helm.db")), "WAL");
    }

    #[test]
    fn pathx_strips_windows_verbatim_prefix_cleanly() {
        assert_eq!(pathx::normalize(r"\\?\C:\Users\demo\sub\..\ok.json"), r"C:\Users\demo\ok.json");
        assert_eq!(pathx::normalize(r"\\?\UNC\server\share\dir\file.json"), r"\\server\share\dir\file.json");
    }
}
