//! Event-driven filesystem watcher for local AI agent log roots.
//!
//! On Windows, uses native `ReadDirectoryChangesW` with overlapped I/O and
//! manual-reset event handles so idle polling drops to 0% CPU and real writes
//! trigger debounced incremental scans with strict path filtering.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tokio::sync::Notify;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchTarget {
    pub agent: String,
    pub path: PathBuf,
    /// When set, only changes whose file name matches this value (ASCII case-insensitive) wake the watcher.
    pub exact_filename: Option<String>,
    /// Whether `ReadDirectoryChangesW` should watch subdirectories (`bWatchSubtree`).
    pub recursive: bool,
}

impl WatchTarget {
    pub fn recursive_dir(agent: String, path: PathBuf) -> Self {
        Self {
            agent,
            path,
            exact_filename: None,
            recursive: true,
        }
    }

    pub fn exact_file(agent: String, dir: PathBuf, filename: String) -> Self {
        Self {
            agent,
            path: dir,
            exact_filename: Some(filename),
            recursive: false,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct WatchBatch {
    pub dirty_agents: HashSet<String>,
    pub dirty_paths: HashSet<String>,
    pub needs_full_survey: bool,
}

#[derive(Default)]
struct SharedState {
    dirty_agents: HashSet<String>,
    dirty_paths: HashSet<String>,
    needs_full_survey: bool,
    has_pending: bool,
    current_roots_key: Vec<(String, String, Option<String>, bool, bool)>,
    desired_roots: Option<Vec<WatchTarget>>,
}

fn canonical_roots_key(roots: &[WatchTarget]) -> Vec<(String, String, Option<String>, bool, bool)> {
    let mut keys: Vec<(String, String, Option<String>, bool, bool)> = roots
        .iter()
        .map(|t| {
            (
                t.agent.clone(),
                t.path.to_string_lossy().to_ascii_lowercase(),
                t.exact_filename.as_ref().map(|f| f.to_ascii_lowercase()),
                t.recursive,
                t.path.exists(),
            )
        })
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

pub struct SourceWatcher {
    state: Arc<Mutex<SharedState>>,
    wake: Arc<Notify>,
    healthy: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    #[cfg(windows)]
    control_event: usize,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl SourceWatcher {
    pub fn start(roots: Vec<(String, PathBuf)>, wake: Arc<Notify>) -> Option<Self> {
        let targets = roots
            .into_iter()
            .map(|(agent, path)| WatchTarget::recursive_dir(agent, path))
            .collect();
        Self::start_targets(targets, wake)
    }

    pub fn start_targets(targets: Vec<WatchTarget>, wake: Arc<Notify>) -> Option<Self> {
        #[cfg(windows)]
        {
            Self::start_windows(targets, wake)
        }
        #[cfg(not(windows))]
        {
            let _ = (targets, wake);
            None
        }
    }

    pub fn update_roots(&self, roots: Vec<(String, PathBuf)>) {
        let targets = roots
            .into_iter()
            .map(|(agent, path)| WatchTarget::recursive_dir(agent, path))
            .collect();
        self.update_targets(targets);
    }

    pub fn update_targets(&self, targets: Vec<WatchTarget>) {
        let next_key = canonical_roots_key(&targets);
        let changed = if let Ok(mut guard) = self.state.lock() {
            if guard.current_roots_key == next_key {
                false
            } else {
                guard.current_roots_key = next_key;
                guard.desired_roots = Some(targets);
                true
            }
        } else {
            false
        };
        if changed {
            #[cfg(windows)]
            signal_event(self.control_event);
        }
    }

    pub fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
    }

    pub fn drain_dirty(&self) -> Option<WatchBatch> {
        let mut guard = self.state.lock().ok()?;
        if !guard.has_pending {
            return None;
        }
        guard.has_pending = false;
        let batch = WatchBatch {
            dirty_agents: std::mem::take(&mut guard.dirty_agents),
            dirty_paths: std::mem::take(&mut guard.dirty_paths),
            needs_full_survey: std::mem::replace(&mut guard.needs_full_survey, false),
        };
        Some(batch)
    }

    /// Re-queues a drained batch when collection was temporarily blocked on lock contention.
    pub fn requeue_dirty(&self, batch: WatchBatch) {
        if let Ok(mut guard) = self.state.lock() {
            guard.dirty_agents.extend(batch.dirty_agents);
            for p in batch.dirty_paths {
                if guard.dirty_paths.len() < 512 {
                    guard.dirty_paths.insert(p);
                } else {
                    guard.needs_full_survey = true;
                }
            }
            guard.needs_full_survey |= batch.needs_full_survey;
            guard.has_pending = true;
        }
        self.wake.notify_one();
    }
}

impl Drop for SourceWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        #[cfg(windows)]
        signal_event(self.control_event);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        #[cfg(windows)]
        close_handle_raw(self.control_event);
    }
}

#[cfg(windows)]
fn signal_event(handle: usize) {
    if handle != 0 {
        // SAFETY: `handle` is an owned Win32 Event handle valid until `Drop` closes it after thread join.
        unsafe {
            windows_sys::Win32::System::Threading::SetEvent(handle as *mut core::ffi::c_void);
        }
    }
}

#[cfg(windows)]
fn close_handle_raw(handle: usize) {
    if handle != 0 {
        // SAFETY: Closing owned Win32 handle once after all users have terminated.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(handle as *mut core::ffi::c_void);
        }
    }
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_IO_PENDING, ERROR_NOTIFY_ENUM_DIR,
        INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
        FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
        FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, ResetEvent, WaitForMultipleObjects,
    };

    const NOTIFY_FILTER: u32 = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_SIZE;
    const BUF_LEN: usize = 32 * 1024;
    const DEBOUNCE_MS: u64 = 2500;
    const MAX_WATCHED_DIRS: usize = 60; // WaitForMultipleObjects limit is 64 (reserve 1 for control_event).

    #[repr(align(4))]
    struct AlignedBuf([u8; BUF_LEN]);

    struct DirWatch {
        agent: String,
        root: PathBuf,
        exact_filename_lower: Option<String>,
        recursive: bool,
        dir_handle: *mut core::ffi::c_void,
        event_handle: *mut core::ffi::c_void,
        overlapped: Box<OVERLAPPED>,
        buffer: Box<AlignedBuf>,
        pending: bool,
    }

    pub(super) fn resolve_watch_dir(root: &Path) -> Option<PathBuf> {
        let meta = std::fs::symlink_metadata(root).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        if meta.is_dir() {
            Some(root.to_path_buf())
        } else if meta.is_file() {
            root.parent().filter(|p| p.is_dir()).map(Path::to_path_buf)
        } else {
            // Never climb to a parent directory for non-existent roots (e.g., `%USERPROFILE%`),
            // because recursive `bWatchSubtree = 1` on home/AppData causes event storms.
            None
        }
    }

    impl DirWatch {
        fn open(
            agent: String,
            watch_dir: PathBuf,
            exact_filename: Option<String>,
            recursive: bool,
        ) -> Option<Self> {
            let wide: Vec<u16> = OsStr::new(&watch_dir)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: Win32 `CreateFileW` with null-terminated UTF-16 path to open a read-only directory handle.
            let dir_handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    core::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    core::ptr::null_mut(),
                )
            };
            if dir_handle == INVALID_HANDLE_VALUE || dir_handle.is_null() {
                return None;
            }
            // SAFETY: Creates an unnamed manual-reset Win32 Event for overlapped directory notifications.
            let event_handle = unsafe { CreateEventW(core::ptr::null(), 1, 0, core::ptr::null()) };
            if event_handle.is_null() {
                unsafe { CloseHandle(dir_handle) };
                return None;
            }
            let mut overlapped: Box<OVERLAPPED> = Box::new(unsafe { core::mem::zeroed() });
            overlapped.hEvent = event_handle;
            let mut watch = Self {
                agent,
                root: watch_dir,
                exact_filename_lower: exact_filename.map(|f| f.to_ascii_lowercase()),
                recursive,
                dir_handle,
                event_handle,
                overlapped,
                buffer: Box::new(AlignedBuf([0u8; BUF_LEN])),
                pending: false,
            };
            if !watch.arm() {
                return None;
            }
            Some(watch)
        }

        fn arm(&mut self) -> bool {
            // SAFETY: `event_handle` and `dir_handle` are valid owned Win32 handles; `buffer` & `overlapped` are heap-pinned.
            unsafe {
                ResetEvent(self.event_handle);
                *self.overlapped = core::mem::zeroed();
                self.overlapped.hEvent = self.event_handle;
                let mut returned = 0u32;
                let ok = ReadDirectoryChangesW(
                    self.dir_handle,
                    self.buffer.0.as_mut_ptr() as *mut core::ffi::c_void,
                    BUF_LEN as u32,
                    if self.recursive { 1 } else { 0 },
                    NOTIFY_FILTER,
                    &mut returned,
                    self.overlapped.as_mut(),
                    None,
                );
                if ok != 0 {
                    self.pending = true;
                    true
                } else {
                    let err = GetLastError();
                    self.pending = err == ERROR_IO_PENDING;
                    self.pending
                }
            }
        }

        fn consume(&mut self) -> Result<Vec<String>, bool> {
            let mut bytes = 0u32;
            // SAFETY: Called only after `event_handle` is signaled; cancels/completes overlapped op on our pinned buffer.
            let ok = unsafe {
                GetOverlappedResult(self.dir_handle, self.overlapped.as_ref(), &mut bytes, 0)
            };
            self.pending = false;
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_NOTIFY_ENUM_DIR {
                    return Err(true); // overflow -> full survey
                }
                return Err(false); // handle invalidated
            }
            if bytes == 0 {
                // Zero bytes returned signals buffer overflow in ReadDirectoryChangesW.
                return Err(true);
            }
            let mut paths = Vec::new();
            let mut offset = 0usize;
            let limit = (bytes as usize).min(BUF_LEN);
            while offset + core::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= limit {
                if offset % 4 != 0 {
                    break;
                }
                // SAFETY: `self.buffer` is 4-byte aligned (`AlignedBuf`) and `offset` is 4-byte aligned and bounds-checked.
                let info = unsafe {
                    &*(self.buffer.0.as_ptr().add(offset) as *const FILE_NOTIFY_INFORMATION)
                };
                let name_bytes = info.FileNameLength as usize;
                let name_start = offset + core::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
                if name_bytes > 0 && name_start + name_bytes <= limit {
                    let utf16_len = name_bytes / 2;
                    let slice = unsafe {
                        core::slice::from_raw_parts(
                            self.buffer.0.as_ptr().add(name_start) as *const u16,
                            utf16_len,
                        )
                    };
                    let rel = String::from_utf16_lossy(slice);
                    let full = self.root.join(rel);
                    paths.push(full.to_string_lossy().to_string());
                }
                if info.NextEntryOffset == 0 {
                    break;
                }
                let next = offset.saturating_add(info.NextEntryOffset as usize);
                if next <= offset || next >= limit {
                    break;
                }
                offset = next;
            }
            Ok(paths)
        }
    }

    impl Drop for DirWatch {
        fn drop(&mut self) {
            // SAFETY: Cancel any pending overlapped I/O before freeing `overlapped` and `buffer`, then close handles.
            unsafe {
                if self.pending {
                    let _ = CancelIoEx(self.dir_handle, self.overlapped.as_ref());
                    let mut transferred = 0u32;
                    let _ = GetOverlappedResult(
                        self.dir_handle,
                        self.overlapped.as_ref(),
                        &mut transferred,
                        1,
                    );
                }
                CloseHandle(self.event_handle);
                CloseHandle(self.dir_handle);
            }
        }
    }

    pub(super) fn is_relevant_watch_path(agent: &str, full_str: &str) -> bool {
        if crate::policy::allowed_file(agent, full_str) {
            return true;
        }
        let lower = full_str.to_ascii_lowercase();
        let file_name = std::path::Path::new(&lower)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if file_name.is_empty() {
            return false;
        }
        // Reject obvious high-churn non-usage artifacts (screenshots, media, scratch, caches, locks).
        const IGNORED_EXTS: [&str; 20] = [
            ".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".ico", ".mp4", ".webm",
            ".html", ".css", ".js", ".ts", ".md", ".txt", ".log", ".lock",
            ".tmp", ".part", "-journal",
        ];
        if IGNORED_EXTS.iter().any(|ext| file_name.ends_with(ext)) {
            return false;
        }
        if agent == "antigravity" {
            // Only wake for transcript logs or conversation metadata files (never browser_evidence/artifacts).
            return file_name == "transcript.jsonl"
                || file_name == "transcript_full.jsonl"
                || file_name.starts_with("conversation_summaries.db")
                || (lower.contains("\\conversations\\") || lower.contains("/conversations/"))
                    && (file_name.ends_with(".pb")
                        || file_name.ends_with(".db")
                        || file_name.ends_with(".db-wal")
                        || file_name.ends_with(".db-shm"));
        }
        if file_name.ends_with(".jsonl")
            || file_name.ends_with(".ndjson")
            || file_name.ends_with(".jsonl.zst")
            || file_name.ends_with(".jsonl.zstd")
            || file_name.ends_with(".json")
            || file_name.ends_with(".csv")
            || file_name.ends_with(".db")
            || file_name.ends_with(".sqlite")
            || file_name.ends_with("-wal")
            || file_name.ends_with("-shm")
            || file_name.ends_with(".vscdb")
            || file_name.ends_with(".vscdb-wal")
        {
            return true;
        }
        // Directory create/rename events have no extension; allow them only if not inside known noise folders.
        !file_name.contains('.') && !lower.contains("\\.git\\") && !lower.contains("\\node_modules\\")
    }

    fn normalize_dir_key(path: &Path) -> String {
        path.to_string_lossy().to_ascii_lowercase()
    }

    fn matches_watch_filter(watch: &DirWatch, full_str: &str) -> bool {
        if let Some(ref exact_lower) = watch.exact_filename_lower {
            let name = std::path::Path::new(full_str)
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase());
            return name.as_deref() == Some(exact_lower.as_str());
        }
        is_relevant_watch_path(&watch.agent, full_str)
    }

    fn build_watches(targets: &[WatchTarget]) -> (Vec<DirWatch>, bool) {
        let mut watches = Vec::new();
        let mut seen = HashSet::new();
        let mut truncated = false;
        for target in targets {
            let Some(watch_dir) = resolve_watch_dir(&target.path) else {
                continue;
            };
            let exact_key = target
                .exact_filename
                .as_ref()
                .map(|f| f.to_ascii_lowercase())
                .unwrap_or_default();
            let key = format!(
                "{}\0{}\0{}\0{}",
                target.agent,
                normalize_dir_key(&watch_dir),
                exact_key,
                target.recursive
            );
            if !seen.insert(key) {
                continue;
            }
            if watches.len() >= MAX_WATCHED_DIRS {
                truncated = true;
                break;
            }
            if let Some(w) = DirWatch::open(
                target.agent.clone(),
                watch_dir,
                target.exact_filename.clone(),
                target.recursive,
            ) {
                watches.push(w);
            }
        }
        (watches, truncated)
    }

    impl SourceWatcher {
        pub(super) fn start_windows(
            roots: Vec<WatchTarget>,
            wake: Arc<Notify>,
        ) -> Option<Self> {
            // SAFETY: Creates an unnamed manual-reset Win32 Event used to wake or stop the watcher thread.
            let control_event = unsafe { CreateEventW(core::ptr::null(), 1, 0, core::ptr::null()) };
            if control_event.is_null() {
                return None;
            }
            let control_usize = control_event as usize;
            let state = Arc::new(Mutex::new(SharedState {
                current_roots_key: canonical_roots_key(&roots),
                ..SharedState::default()
            }));
            let healthy = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(AtomicBool::new(false));

            let thread_state = Arc::clone(&state);
            let thread_healthy = Arc::clone(&healthy);
            let thread_stop = Arc::clone(&stop);
            let thread_wake = Arc::clone(&wake);

            let handle = std::thread::Builder::new()
                .name("helm-source-watcher".to_owned())
                .spawn(move || {
                    let ctrl = control_usize as *mut core::ffi::c_void;
                    let (mut watches, mut truncated) = build_watches(&roots);
                    thread_healthy.store(!watches.is_empty() && !truncated, Ordering::Release);

                    let mut debounce_deadline: Option<Instant> = None;
                    let mut pending_agents: HashSet<String> = HashSet::new();
                    let mut pending_paths: HashSet<String> = HashSet::new();
                    let mut pending_overflow = false;

                    while !thread_stop.load(Ordering::Acquire) {
                        let mut handles: Vec<*mut core::ffi::c_void> =
                            Vec::with_capacity(watches.len() + 1);
                        handles.push(ctrl);
                        for w in &watches {
                            handles.push(w.event_handle);
                        }
                        let wait_ms = match debounce_deadline {
                            Some(deadline) => {
                                let rem = deadline.saturating_duration_since(Instant::now());
                                rem.as_millis().clamp(1, DEBOUNCE_MS as u128) as u32
                            }
                            None => 30_000,
                        };
                        // SAFETY: `handles` contains 1..=61 valid Win32 Event handles owned by this thread or `SourceWatcher`.
                        let signaled = unsafe {
                            WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, wait_ms)
                        };
                        if thread_stop.load(Ordering::Acquire) {
                            break;
                        }
                        if signaled == WAIT_OBJECT_0 {
                            unsafe { ResetEvent(ctrl) };
                            let new_roots = thread_state
                                .lock()
                                .ok()
                                .and_then(|mut s| s.desired_roots.take());
                            if let Some(next_roots) = new_roots {
                                drop(watches);
                                let built = build_watches(&next_roots);
                                watches = built.0;
                                truncated = built.1;
                                thread_healthy
                                    .store(!watches.is_empty() && !truncated, Ordering::Release);
                            }
                        } else if signaled > WAIT_OBJECT_0
                            && (signaled - WAIT_OBJECT_0) as usize <= watches.len()
                        {
                            let idx = (signaled - WAIT_OBJECT_0) as usize - 1;
                            let agent = watches[idx].agent.clone();
                            match watches[idx].consume() {
                                Ok(paths) => {
                                    let mut relevant_any = false;
                                    for p in paths {
                                        if !matches_watch_filter(&watches[idx], &p) {
                                            continue;
                                        }
                                        relevant_any = true;
                                        if pending_paths.len() < 512 {
                                            pending_paths.insert(p);
                                        } else {
                                            pending_overflow = true;
                                        }
                                    }
                                    if relevant_any {
                                        pending_agents.insert(agent);
                                    }
                                    if !watches[idx].arm() {
                                        watches.remove(idx);
                                        pending_overflow = true;
                                        thread_healthy.store(false, Ordering::Release);
                                    }
                                }
                                Err(overflow) => {
                                    pending_agents.insert(agent);
                                    pending_overflow = true;
                                    if !overflow || !watches[idx].arm() {
                                        watches.remove(idx);
                                        thread_healthy.store(false, Ordering::Release);
                                    }
                                }
                            }
                            if debounce_deadline.is_none() && (!pending_agents.is_empty() || pending_overflow) {
                                debounce_deadline =
                                    Some(Instant::now() + Duration::from_millis(DEBOUNCE_MS));
                            }
                        } else if signaled != WAIT_TIMEOUT {
                            // Unexpected wait failure: mark unhealthy so fallback polling takes over.
                            thread_healthy.store(false, Ordering::Release);
                            std::thread::sleep(Duration::from_millis(500));
                        }

                        if let Some(deadline) = debounce_deadline {
                            if Instant::now() >= deadline {
                                debounce_deadline = None;
                                if !pending_agents.is_empty() || pending_overflow {
                                    if let Ok(mut shared) = thread_state.lock() {
                                        shared.dirty_agents.extend(pending_agents.drain());
                                        shared.dirty_paths.extend(pending_paths.drain());
                                        shared.needs_full_survey |= pending_overflow;
                                        shared.has_pending = true;
                                    }
                                    pending_overflow = false;
                                    thread_wake.notify_one();
                                }
                            }
                        }
                    }
                    drop(watches);
                });
            let handle = match handle {
                Ok(h) => h,
                Err(_) => {
                    close_handle_raw(control_usize);
                    return None;
                }
            };

            Some(Self {
                state,
                wake,
                healthy,
                stop,
                control_event: control_usize,
                handle: Some(handle),
            })
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::tempdir;

    #[test]
    fn windows_watcher_detects_file_write_and_debounces() {
        let dir = tempdir().unwrap();
        let wake = Arc::new(Notify::new());
        let watcher = SourceWatcher::start(
            vec![("codex".to_owned(), dir.path().to_path_buf())],
            Arc::clone(&wake),
        )
        .expect("watcher should start on temp dir");
        // Wait briefly for thread startup
        std::thread::sleep(Duration::from_millis(60));
        assert!(watcher.is_healthy());
        assert!(watcher.drain_dirty().is_none());

        std::fs::write(dir.path().join("session.jsonl"), "{\"ok\":true}\n").unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let notified = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), wake.notified())
                .await
                .is_ok()
        });
        assert!(notified, "watcher should notify within 5s of file write");
        let batch = watcher.drain_dirty().expect("dirty batch should exist");
        assert!(batch.dirty_agents.contains("codex"));
        assert!(watcher.drain_dirty().is_none());
    }

    #[test]
    fn missing_agent_root_never_watches_parent_directory_and_adopts_on_creation() {
        let parent = tempdir().unwrap();
        let existing = parent.path().join("codex-existing");
        let missing = parent.path().join("continue-missing");
        std::fs::create_dir_all(&existing).unwrap();

        assert!(win_impl::resolve_watch_dir(&missing).is_none());
        assert_eq!(win_impl::resolve_watch_dir(&existing), Some(existing.clone()));

        let wake = Arc::new(Notify::new());
        let roots = vec![
            ("codex".to_owned(), existing.clone()),
            ("continue".to_owned(), missing.clone()),
        ];
        let watcher = SourceWatcher::start(roots.clone(), Arc::clone(&wake))
            .expect("watcher should start on existing dir");
        std::thread::sleep(Duration::from_millis(60));
        assert!(watcher.is_healthy());

        // Writing to the parent directory (simulating unrelated files in %USERPROFILE%) must NOT wake watcher.
        std::fs::write(parent.path().join("unrelated.tmp"), "noise").unwrap();
        std::thread::sleep(Duration::from_millis(550));
        assert!(
            watcher.drain_dirty().is_none(),
            "parent directory must never be recursively watched for missing roots"
        );

        // Once the missing agent dir is created, `update_roots` detects the existence flip and adopts it.
        std::fs::create_dir_all(&missing).unwrap();
        watcher.update_roots(roots);
        std::thread::sleep(Duration::from_millis(80));
        std::fs::write(missing.join("devdata.sqlite"), "data").unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let notified = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), wake.notified())
                .await
                .is_ok()
        });
        assert!(notified, "newly created agent root should be watched after update_roots");
        let batch = watcher.drain_dirty().expect("dirty batch should exist");
        assert!(batch.dirty_agents.contains("continue"));
    }

    #[test]
    fn exact_filename_non_recursive_watch_ignores_sibling_and_nested_writes() {
        let dir = tempdir().unwrap();
        let nested = dir.path().join("statusline");
        std::fs::create_dir_all(&nested).unwrap();
        let wake = Arc::new(Notify::new());
        let watcher = SourceWatcher::start_targets(
            vec![WatchTarget::exact_file(
                "cursor".to_owned(),
                dir.path().to_path_buf(),
                "cursor-synced-usage.csv".to_owned(),
            )],
            Arc::clone(&wake),
        )
        .expect("exact-file watcher should start");
        std::thread::sleep(Duration::from_millis(60));
        assert!(watcher.is_healthy());

        // Writing Helm's own quota state files in the same directory or nested folder must NOT trigger a wake.
        for i in 0..5 {
            std::fs::write(dir.path().join("quota-accounts.json"), format!("{{\"tick\":{i}}}")).unwrap();
            std::fs::write(dir.path().join("read-history.json"), format!("{{\"tick\":{i}}}")).unwrap();
            std::fs::write(nested.join("claude.json"), format!("{{\"tick\":{i}}}")).unwrap();
        }
        std::thread::sleep(Duration::from_millis(2800));
        assert!(
            watcher.drain_dirty().is_none(),
            "unrelated sibling/nested files in Helm quota dir must never self-trigger cursor watch"
        );

        // Writing the exact target file MUST still wake the watcher cleanly.
        std::fs::write(dir.path().join("cursor-synced-usage.csv"), "date,model\n").unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let notified = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), wake.notified())
                .await
                .is_ok()
        });
        assert!(notified, "exact target CSV write should notify watcher");
        let batch = watcher.drain_dirty().expect("dirty batch should exist");
        assert!(batch.dirty_agents.contains("cursor"));
    }

    #[test]
    fn relevant_watch_path_filters_media_and_antigravity_non_transcript_noise() {
        assert!(!win_impl::is_relevant_watch_path("antigravity", r"X:\synthetic\.gemini\antigravity\brain\abc\browser_evidence\step.png"));
        assert!(!win_impl::is_relevant_watch_path("antigravity", r"X:\synthetic\.gemini\antigravity\brain\abc\implementation_plan.md"));
        assert!(win_impl::is_relevant_watch_path("antigravity", r"X:\synthetic\.gemini\antigravity\brain\abc\.system_generated\logs\transcript.jsonl"));
        assert!(win_impl::is_relevant_watch_path("antigravity", r"X:\synthetic\.gemini\antigravity\conversations\123.pb"));
        assert!(!win_impl::is_relevant_watch_path("codex", r"X:\synthetic\.codex\tmp\capture.webp"));
        assert!(win_impl::is_relevant_watch_path("codex", r"X:\synthetic\.codex\sessions\2026\rollout.jsonl"));
    }
}
