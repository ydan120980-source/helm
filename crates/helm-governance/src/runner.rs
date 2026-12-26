//! Bounded subprocess execution with Windows Win32 Job Object process-tree reaping,
//! windowless launch (`CREATE_NO_WINDOW`), separate stdout/stderr pipes, cancellation,
//! and pre-flight RAM/disk resource checks.
//!
//! Scope boundary vs `quota-engine::windows_job`:
//! `quota-engine` launches pinned SHA-256 authenticated CLIs with strict binary verification;
//! `helm-governance::runner` runs user-installed repository developer tools resolved from
//! project `node_modules/.bin` and user `PATH` inside a kill-on-close Job Object.

use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Polling gap above this threshold between two consecutive ~15 ms wait ticks indicates
/// the OS suspended/hibernated the machine; we extend the timeout deadline by the sleep
/// gap so waking a laptop never causes a spurious governance timeout.
const SUSPEND_GAP_THRESHOLD: Duration = Duration::from_secs(5);
const NORMAL_TICK_BUDGET: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
struct SuspendAwareClock {
    started: Instant,
    deadline: Instant,
    last_mono: Instant,
    suspended: Duration,
}

impl SuspendAwareClock {
    fn from_parts(now_mono: Instant, timeout: Duration) -> Self {
        Self {
            started: now_mono,
            deadline: now_mono + timeout,
            last_mono: now_mono,
            suspended: Duration::ZERO,
        }
    }

    fn tick(&mut self) -> bool {
        self.tick_at(Instant::now())
    }

    fn tick_at(&mut self, now_mono: Instant) -> bool {
        let mono_step = now_mono.saturating_duration_since(self.last_mono);
        // Only deduct when monotonic clock itself jumps across an OS sleep/hibernate gap,
        // avoiding double-deduction or NTP wall-clock jump pollution.
        if mono_step >= SUSPEND_GAP_THRESHOLD {
            let sleep_gap = mono_step.saturating_sub(NORMAL_TICK_BUDGET);
            self.deadline += sleep_gap;
            self.suspended += sleep_gap;
        }
        self.last_mono = now_mono;
        now_mono >= self.deadline
    }

    fn active_elapsed_ms(&self, now_mono: Instant) -> u64 {
        let total = now_mono.saturating_duration_since(self.started);
        total.saturating_sub(self.suspended).as_millis() as u64
    }
}

#[derive(Debug, Clone)]
pub struct RunSpec {
    pub executable: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    /// When true on Windows, `args[0]` is a raw trusted shell command executed via
    /// unquoted `cmd.exe /d /s /c "<raw>"` without MSVC argument escaping.
    pub raw_windows_shell: bool,
}

impl RunSpec {
    pub fn new(executable: PathBuf, args: Vec<String>, cwd: PathBuf) -> Self {
        Self {
            executable,
            args,
            cwd,
            env: BTreeMap::new(),
            timeout: Duration::from_secs(30),
            max_output_bytes: 512 * 1024,
            raw_windows_shell: false,
        }
    }

    pub fn windows_shell(command: String, cwd: PathBuf) -> Self {
        let system_root = env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
        let cmd_exe = PathBuf::from(system_root).join("System32").join("cmd.exe");
        Self {
            executable: cmd_exe,
            args: vec![command],
            cwd,
            env: BTreeMap::new(),
            timeout: Duration::from_secs(30),
            max_output_bytes: 512 * 1024,
            raw_windows_shell: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub canceled: bool,
    pub truncated: bool,
    pub duration_ms: u64,
}

impl RunOutcome {
    pub fn success(&self) -> bool {
        !self.timed_out && !self.canceled && self.exit_code == Some(0)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SystemResources {
    pub free_ram_mb: Option<u64>,
    pub free_disk_mb: Option<u64>,
}

/// Builds a git argument list prefixed with `project_workspace::SAFE_GIT_PREFIX`
/// so repository-local `.git/config` hooks (`core.fsmonitor`, `diff.external`, `core.textconv`)
/// can never execute during passive or interactive inspection.
pub(crate) fn safe_git_args(args: &[&str]) -> Vec<String> {
    let mut out = Vec::with_capacity(project_workspace::SAFE_GIT_PREFIX.len() + args.len());
    for flag in project_workspace::SAFE_GIT_PREFIX {
        out.push((*flag).to_owned());
    }
    for arg in args {
        out.push((*arg).to_owned());
    }
    out
}

/// Resolves an executable from `extra_dirs` first, then absolute `PATH` entries, then common user tool dirs.
pub fn find_executable(names: &[&str], extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    for dir in extra_dirs {
        if dir.is_absolute() && dir.is_dir() {
            search_dirs.push(dir.clone());
        }
    }
    if let Some(path_var) = env::var_os("PATH") {
        search_dirs.extend(env::split_paths(&path_var).filter(|d| d.is_absolute()));
    }
    if let Some(home) = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")) {
        let h = PathBuf::from(home);
        for rel in [".cargo/bin", ".local/bin", "scoop/shims"] {
            let candidate = h.join(rel);
            if candidate.is_dir() {
                search_dirs.push(candidate);
            }
        }
    }

    for dir in &search_dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn run_command(spec: &RunSpec, is_canceled: &(dyn Fn() -> bool + Sync)) -> Result<RunOutcome, String> {
    #[cfg(windows)]
    {
        win_impl::run_windows(spec, is_canceled)
    }
    #[cfg(not(windows))]
    {
        unix_impl::run_unix(spec, is_canceled)
    }
}

pub fn probe_system_resources(target_dir: &Path) -> SystemResources {
    #[cfg(windows)]
    {
        win_impl::probe_resources(target_dir)
    }
    #[cfg(not(windows))]
    {
        let _ = target_dir;
        SystemResources {
            free_ram_mb: None,
            free_disk_mb: None,
        }
    }
}

/// Internal host runtime environment variable prefixes that MUST NOT leak from the Helm
/// desktop process into repository lint/test subprocesses (e.g. `QUOTADOCK_CURSOR_SYNC_CSV`
/// would otherwise pollute isolated usage-engine tests running under `cargo test`).
pub(crate) fn is_host_internal_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.starts_with("QUOTADOCK_")
        || upper.starts_with("HELM_INTERNAL_")
        || upper.starts_with("TAURI_")
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::ffi::{OsStr, OsString};
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED, HANDLE, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    };
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::ReadFile;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::Pipes::{CreatePipe, PeekNamedPipe};
    use windows::Win32::System::Threading::{
        CreateProcessW, GetExitCodeProcess, ResumeThread, TerminateProcess, WaitForSingleObject,
        CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
        STARTF_USESTDHANDLES, STARTUPINFOW,
    };

    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
        fn SetHandleInformation(h_object: HANDLE, dw_mask: u32, dw_flags: u32) -> i32;
    }

    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    const DRAIN_BUDGET_PER_TICK: usize = 64 * 1024;

    pub(super) fn probe_resources(target_dir: &Path) -> SystemResources {
        let free_ram_mb = {
            let mut status = MemoryStatusEx {
                dw_length: size_of::<MemoryStatusEx>() as u32,
                dw_memory_load: 0,
                ull_total_phys: 0,
                ull_avail_phys: 0,
                ull_total_page_file: 0,
                ull_avail_page_file: 0,
                ull_total_virtual: 0,
                ull_avail_virtual: 0,
                ull_avail_extended_virtual: 0,
            };
            // SAFETY: `status` has valid `dw_length` and lives for the duration of the Win32 call.
            let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
            (ok != 0).then_some(status.ull_avail_phys / (1024 * 1024))
        };

        let free_disk_mb = {
            let wide_dir: Vec<u16> = target_dir
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut avail = 0u64;
            let mut total = 0u64;
            let mut total_free = 0u64;
            // SAFETY: `wide_dir` is NUL-terminated UTF-16 and output pointers are valid stack locals.
            let ok = unsafe {
                GetDiskFreeSpaceExW(wide_dir.as_ptr(), &mut avail, &mut total, &mut total_free)
            };
            (ok != 0).then_some(avail / (1024 * 1024))
        };

        SystemResources {
            free_ram_mb,
            free_disk_mb,
        }
    }

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                // SAFETY: Owned Win32 kernel handle closed once on drop.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn create_pipe_inheritable_write() -> Result<(OwnedHandle, OwnedHandle), String> {
        let mut read = HANDLE::default();
        let mut write = HANDLE::default();
        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            bInheritHandle: true.into(),
            ..Default::default()
        };
        // SAFETY: `read`, `write`, and `attrs` are valid initialized stack structs.
        unsafe { CreatePipe(&mut read, &mut write, Some(&attrs), 16 * 1024) }
            .map_err(|_| "RUNNER_PIPE_FAILED".to_owned())?;
        let read_owned = OwnedHandle(read);
        let write_owned = OwnedHandle(write);
        // Prevent parent's read handle from leaking into concurrent child processes.
        // SAFETY: `read_owned.0` is a valid newly created pipe handle.
        let _ = unsafe { SetHandleInformation(read_owned.0, HANDLE_FLAG_INHERIT, 0) };
        Ok((read_owned, write_owned))
    }

    fn create_pipe_inheritable_read() -> Result<(OwnedHandle, OwnedHandle), String> {
        let mut read = HANDLE::default();
        let mut write = HANDLE::default();
        let attrs = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            bInheritHandle: true.into(),
            ..Default::default()
        };
        // SAFETY: `read`, `write`, and `attrs` are valid initialized stack structs.
        unsafe { CreatePipe(&mut read, &mut write, Some(&attrs), 4096) }
            .map_err(|_| "RUNNER_PIPE_FAILED".to_owned())?;
        let read_owned = OwnedHandle(read);
        let write_owned = OwnedHandle(write);
        // Prevent parent's write handle from leaking into concurrent child processes.
        // SAFETY: `write_owned.0` is a valid newly created pipe handle.
        let _ = unsafe { SetHandleInformation(write_owned.0, HANDLE_FLAG_INHERIT, 0) };
        Ok((read_owned, write_owned))
    }

    fn wide_nul(s: &OsStr) -> Result<Vec<u16>, String> {
        let mut v: Vec<u16> = s.encode_wide().collect();
        if v.contains(&0) {
            return Err("RUNNER_ARG_INVALID".to_owned());
        }
        v.push(0);
        Ok(v)
    }

    fn quote_arg(value: &OsStr, out: &mut Vec<u16>) -> Result<(), String> {
        let slash = u16::from(b'\\');
        let quote = u16::from(b'"');
        let cr = u16::from(b'\r');
        let lf = u16::from(b'\n');
        let mut slashes = 0usize;
        out.push(quote);
        for unit in value.encode_wide() {
            if unit == 0 || unit == cr || unit == lf || out.len() + slashes > 32_000 {
                return Err("RUNNER_ARG_INVALID".to_owned());
            }
            if unit == slash {
                slashes += 1;
                continue;
            }
            let count = if unit == quote {
                2 * slashes + 1
            } else {
                slashes
            };
            out.extend(std::iter::repeat_n(slash, count));
            out.push(unit);
            slashes = 0;
        }
        out.extend(std::iter::repeat_n(slash, 2 * slashes));
        out.push(quote);
        Ok(())
    }

    fn validate_batch_arg(value: &str) -> Result<(), String> {
        if value
            .chars()
            .any(|c| matches!(c, '\0' | '\r' | '\n' | '&' | '|' | '<' | '>' | '^' | '%' | '!' | '"'))
        {
            return Err("RUNNER_ARG_INVALID".to_owned());
        }
        Ok(())
    }

    fn build_env_block(overrides: &BTreeMap<String, String>) -> Result<Vec<u16>, String> {
        let mut merged: BTreeMap<String, (OsString, OsString)> = BTreeMap::new();
        for (k, v) in env::vars_os() {
            if let Some(ks) = k.to_str() {
                if !ks.is_empty() && !ks.contains('=') && !is_host_internal_env_key(ks) {
                    merged.insert(ks.to_ascii_uppercase(), (k, v));
                }
            }
        }
        for (k, v) in overrides {
            if !k.is_empty() && !k.contains('=') {
                merged.insert(
                    k.to_ascii_uppercase(),
                    (OsString::from(k), OsString::from(v)),
                );
            }
        }
        let mut block = Vec::new();
        for (_, (k, v)) in merged {
            block.extend(k.encode_wide());
            block.push(u16::from(b'='));
            block.extend(v.encode_wide());
            block.push(0);
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        Ok(block)
    }

    fn is_pipe_closed(err: &windows::core::Error) -> bool {
        let code = err.code();
        code == windows::core::HRESULT::from_win32(ERROR_BROKEN_PIPE.0)
            || code == windows::core::HRESULT::from_win32(ERROR_PIPE_NOT_CONNECTED.0)
    }

    fn drain_pipe(
        pipe: &OwnedHandle,
        out: &mut Vec<u8>,
        max_bytes: usize,
        truncated: &mut bool,
        budget_bytes: usize,
    ) -> bool {
        let mut any = false;
        let mut drained = 0usize;
        let mut buf = [0u8; 8192];
        while drained < budget_bytes {
            let mut avail = 0u32;
            // SAFETY: `pipe` is an owned read-end pipe handle; `avail` is a valid stack u32.
            match unsafe { PeekNamedPipe(pipe.0, None, 0, None, Some(&mut avail), None) } {
                Ok(()) => {}
                Err(e) if is_pipe_closed(&e) => break,
                Err(_) => break,
            }
            if avail == 0 {
                break;
            }
            let remaining_budget = budget_bytes.saturating_sub(drained).max(1);
            let want = (avail as usize).min(buf.len()).min(remaining_budget);
            let mut read = 0u32;
            // SAFETY: `avail > 0` guarantees ReadFile returns immediately without blocking.
            if unsafe { ReadFile(pipe.0, Some(&mut buf[..want]), Some(&mut read), None) }.is_err()
                || read == 0
            {
                break;
            }
            any = true;
            drained += read as usize;
            let chunk = &buf[..read as usize];
            if out.len() < max_bytes {
                let keep = (max_bytes - out.len()).min(chunk.len());
                out.extend_from_slice(&chunk[..keep]);
                if keep < chunk.len() {
                    *truncated = true;
                }
            } else {
                *truncated = true;
            }
        }
        any
    }

    fn is_batch_script(path: &Path) -> bool {
        path.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat")
        })
    }

    pub(super) fn run_windows(
        spec: &RunSpec,
        is_canceled: &(dyn Fn() -> bool + Sync),
    ) -> Result<RunOutcome, String> {
        let started = Instant::now();
        if is_canceled() {
            return Ok(RunOutcome {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                canceled: true,
                truncated: false,
                duration_ms: 0,
            });
        }
        if !spec.cwd.is_dir() {
            return Err("RUNNER_CWD_INVALID".to_owned());
        }

        let (launch_exe, cmdline) = if spec.raw_windows_shell {
            let system_root = env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
            let cmd_exe = PathBuf::from(system_root).join("System32").join("cmd.exe");
            let raw_cmd = spec.args.first().map(String::as_str).unwrap_or("");
            if raw_cmd.trim().is_empty() || raw_cmd.contains('\0') || raw_cmd.contains('\r') || raw_cmd.contains('\n') {
                return Err("RUNNER_RAW_SHELL_INVALID".to_owned());
            }
            let mut line = Vec::new();
            quote_arg(cmd_exe.as_os_str(), &mut line)?;
            for flag in ["/d", "/s", "/c"] {
                line.push(u16::from(b' '));
                line.extend(flag.encode_utf16());
            }
            line.push(u16::from(b' '));
            line.push(u16::from(b'"'));
            line.extend(raw_cmd.encode_utf16());
            line.push(u16::from(b'"'));
            line.push(0);
            (cmd_exe, line)
        } else if is_batch_script(&spec.executable) {
            let system_root = env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
            let cmd_exe = PathBuf::from(system_root).join("System32").join("cmd.exe");
            let mut inner = Vec::new();
            validate_batch_arg(&spec.executable.to_string_lossy())?;
            quote_arg(spec.executable.as_os_str(), &mut inner)?;
            for arg in &spec.args {
                validate_batch_arg(arg)?;
                inner.push(u16::from(b' '));
                quote_arg(OsStr::new(arg), &mut inner)?;
            }
            let mut line = Vec::new();
            quote_arg(cmd_exe.as_os_str(), &mut line)?;
            for flag in ["/d", "/s", "/c"] {
                line.push(u16::from(b' '));
                line.extend(flag.encode_utf16());
            }
            line.push(u16::from(b' '));
            line.push(u16::from(b'"'));
            line.extend(inner);
            line.push(u16::from(b'"'));
            line.push(0);
            (cmd_exe, line)
        } else {
            let mut line = Vec::new();
            quote_arg(spec.executable.as_os_str(), &mut line)?;
            for arg in &spec.args {
                line.push(u16::from(b' '));
                quote_arg(OsStr::new(arg), &mut line)?;
            }
            line.push(0);
            (spec.executable.clone(), line)
        };

        let clean_cwd: PathBuf = {
            let raw = spec.cwd.to_string_lossy();
            if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
                PathBuf::from(format!(r"\\{rest}"))
            } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
                let bytes = rest.as_bytes();
                if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                    PathBuf::from(rest)
                } else {
                    spec.cwd.clone()
                }
            } else {
                spec.cwd.clone()
            }
        };
        let exe_w = wide_nul(launch_exe.as_os_str())?;
        let cwd_w = wide_nul(clean_cwd.as_os_str())?;
        let mut cmd_w = cmdline;
        let env_w = build_env_block(&spec.env)?;

        // SAFETY: Unnamed kernel Job Object with default security attributes.
        let job = OwnedHandle(
            unsafe { CreateJobObjectW(None, PCWSTR::null()) }
                .map_err(|_| "RUNNER_JOB_FAILED".to_owned())?,
        );
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` matches `JobObjectExtendedLimitInformation` layout.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|_| "RUNNER_JOB_FAILED".to_owned())?;

        let (stdin_r, stdin_w) = create_pipe_inheritable_read()?;
        drop(stdin_w); // Close write end immediately so child sees EOF on stdin.
        let (stdout_r, stdout_w) = create_pipe_inheritable_write()?;
        let (stderr_r, stderr_w) = create_pipe_inheritable_write()?;

        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: stdin_r.0,
            hStdOutput: stdout_w.0,
            hStdError: stderr_w.0,
            ..Default::default()
        };
        let mut proc_info = PROCESS_INFORMATION::default();
        let flags = CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT;
        // SAFETY: All UTF-16 buffers and startup handles remain live across `CreateProcessW`.
        unsafe {
            CreateProcessW(
                PCWSTR(exe_w.as_ptr()),
                Some(PWSTR(cmd_w.as_mut_ptr())),
                None,
                None,
                true,
                flags,
                Some(env_w.as_ptr().cast()),
                PCWSTR(cwd_w.as_ptr()),
                &startup,
                &mut proc_info,
            )
        }
        .map_err(|_| "RUNNER_SPAWN_FAILED".to_owned())?;

        let process = OwnedHandle(proc_info.hProcess);
        let thread = OwnedHandle(proc_info.hThread);
        // Drop parent copies of child-side pipe handles immediately so EOF triggers on exit.
        drop(stdin_r);
        drop(stdout_w);
        drop(stderr_w);

        // SAFETY: Suspended process is assigned to `job` before its primary thread resumes.
        if unsafe { AssignProcessToJobObject(job.0, process.0) }.is_err() {
            unsafe {
                let _ = TerminateProcess(process.0, 1);
            }
            return Err("RUNNER_JOB_ASSIGN_FAILED".to_owned());
        }
        // SAFETY: Primary thread handle belongs to the just-assigned process.
        if unsafe { ResumeThread(thread.0) } == u32::MAX {
            unsafe {
                let _ = TerminateJobObject(job.0, 1);
            }
            return Err("RUNNER_RESUME_FAILED".to_owned());
        }
        drop(thread);

        let mut clock = SuspendAwareClock::from_parts(started, spec.timeout);
        let mut stdout_bytes = Vec::new();
        let mut stderr_bytes = Vec::new();
        let mut truncated = false;
        let mut timed_out = false;
        let mut canceled = false;
        let mut exit_code: Option<i32> = None;

        loop {
            let read_out = drain_pipe(
                &stdout_r,
                &mut stdout_bytes,
                spec.max_output_bytes,
                &mut truncated,
                DRAIN_BUDGET_PER_TICK,
            );
            let read_err = drain_pipe(
                &stderr_r,
                &mut stderr_bytes,
                spec.max_output_bytes,
                &mut truncated,
                DRAIN_BUDGET_PER_TICK,
            );

            if is_canceled() {
                canceled = true;
                // SAFETY: Reap entire child process tree on cancellation.
                unsafe {
                    let _ = TerminateJobObject(job.0, 1);
                }
                break;
            }
            if clock.tick() {
                timed_out = true;
                // SAFETY: Reap entire child process tree on timeout.
                unsafe {
                    let _ = TerminateJobObject(job.0, 1);
                }
                break;
            }

            let wait_ms = if read_out || read_err { 0 } else { 15 };
            // SAFETY: `process.0` is an owned live process handle.
            let waited = unsafe { WaitForSingleObject(process.0, wait_ms) };
            if waited == WAIT_OBJECT_0 {
                let mut code = 0u32;
                if unsafe { GetExitCodeProcess(process.0, &mut code) }.is_ok() {
                    exit_code = Some(code as i32);
                }
                // Drain remaining buffered pipe bytes after exit (bounded to prevent lingering descendant stall).
                let final_budget = spec.max_output_bytes.max(DRAIN_BUDGET_PER_TICK);
                drain_pipe(&stdout_r, &mut stdout_bytes, spec.max_output_bytes, &mut truncated, final_budget);
                drain_pipe(&stderr_r, &mut stderr_bytes, spec.max_output_bytes, &mut truncated, final_budget);
                // Reap any lingering detached descendants inside this job.
                unsafe {
                    let _ = TerminateJobObject(job.0, 0);
                }
                break;
            } else if waited != WAIT_TIMEOUT {
                unsafe {
                    let _ = TerminateJobObject(job.0, 1);
                }
                break;
            }
        }

        Ok(RunOutcome {
            exit_code,
            stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
            timed_out,
            canceled,
            truncated,
            duration_ms: clock.active_elapsed_ms(Instant::now()),
        })
    }
}

#[cfg(not(windows))]
mod unix_impl {
    use super::*;
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::thread;

    fn read_capped<R: Read + Send + 'static>(mut reader: R, max_bytes: usize) -> thread::JoinHandle<(Vec<u8>, bool)> {
        thread::spawn(move || {
            let mut out = Vec::new();
            let mut truncated = false;
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if out.len() < max_bytes {
                    let keep = (max_bytes - out.len()).min(n);
                    out.extend_from_slice(&buf[..keep]);
                    if keep < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
            (out, truncated)
        })
    }

    pub(super) fn run_unix(
        spec: &RunSpec,
        is_canceled: &(dyn Fn() -> bool + Sync),
    ) -> Result<RunOutcome, String> {
        let started = Instant::now();
        if is_canceled() {
            return Ok(RunOutcome {
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                canceled: true,
                truncated: false,
                duration_ms: 0,
            });
        }
        let mut cmd = Command::new(&spec.executable);
        cmd.args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, _) in env::vars_os() {
            if let Some(ks) = k.to_str() {
                if is_host_internal_env_key(ks) {
                    cmd.env_remove(&k);
                }
            }
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().map_err(|_| "RUNNER_SPAWN_FAILED".to_owned())?;
        let out_handle = child.stdout.take().map(|r| read_capped(r, spec.max_output_bytes));
        let err_handle = child.stderr.take().map(|r| read_capped(r, spec.max_output_bytes));

        let mut clock = SuspendAwareClock::from_parts(started, spec.timeout);
        let mut timed_out = false;
        let mut canceled = false;
        let mut exit_code = None;

        loop {
            if is_canceled() {
                canceled = true;
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            if clock.tick() {
                timed_out = true;
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    exit_code = status.code();
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(15)),
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }

        // On timeout/cancel, do not block forever joining pipe readers if a detached grandchild
        // kept stdout/stderr inherited on Unix.
        let (stdout_bytes, out_trunc) = if timed_out || canceled {
            (Vec::new(), false)
        } else {
            out_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default()
        };
        let (stderr_bytes, err_trunc) = if timed_out || canceled {
            (Vec::new(), false)
        } else {
            err_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default()
        };

        Ok(RunOutcome {
            exit_code,
            stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
            timed_out,
            canceled,
            truncated: out_trunc || err_trunc,
            duration_ms: clock.active_elapsed_ms(Instant::now()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    #[test]
    fn suspend_aware_clock_deducts_os_sleep_gap_from_timeout() {
        let base_mono = Instant::now();
        let mut clock = SuspendAwareClock::from_parts(base_mono, Duration::from_secs(10));

        // 1s of active work -> not timed out
        assert!(!clock.tick_at(base_mono + Duration::from_secs(1)));
        // Laptop sleeps for 120s between two polling ticks -> deadline extends, NOT timed out
        assert!(!clock.tick_at(base_mono + Duration::from_secs(121)));
        assert!(clock.active_elapsed_ms(base_mono + Duration::from_secs(121)) < 2000);
        // Normal active polling ticks (1s each, below SUSPEND_GAP_THRESHOLD) -> times out after ~9s more active work
        let mut expired = false;
        for sec in 122..=132 {
            if clock.tick_at(base_mono + Duration::from_secs(sec)) {
                expired = true;
                break;
            }
        }
        assert!(expired, "active ticking after wake must still enforce the original timeout");
    }

    #[cfg(windows)]
    #[test]
    fn windows_runner_enforces_timeout_and_cancel_under_continuous_output() {
        let Some(node) = find_executable(&["node.exe"], &[]) else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();

        // 1. Deterministic output capping & truncation check (independent of CI runner startup speed).
        let mut trunc_spec = RunSpec::new(
            node.clone(),
            vec![
                "-e".to_owned(),
                "process.stdout.write('z'.repeat(8192));".to_owned(),
            ],
            tmp.path().to_path_buf(),
        );
        trunc_spec.timeout = Duration::from_secs(10);
        trunc_spec.max_output_bytes = 1024;
        let trunc_out = run_command(&trunc_spec, &|| false).unwrap();
        assert!(trunc_out.success(), "finite output command should succeed");
        assert!(trunc_out.truncated, "output exceeding max_output_bytes must mark truncated");
        assert_eq!(trunc_out.stdout.len(), 1024);

        // 2. Continuous high-volume stdout stream must NOT starve timeout enforcement.
        let mut spec = RunSpec::new(
            node.clone(),
            vec![
                "-e".to_owned(),
                "const chunk = 'x'.repeat(4096); while (true) { process.stdout.write(chunk); }".to_owned(),
            ],
            tmp.path().to_path_buf(),
        );
        spec.timeout = Duration::from_millis(1200);
        spec.max_output_bytes = 4096;
        let out = run_command(&spec, &|| false).unwrap();
        assert!(out.timed_out, "continuous output must still trigger timeout");
        assert!(out.duration_ms < 5000, "must reap quickly, got {}ms", out.duration_ms);

        // 3. Cancel signal must terminate continuous output immediately.
        let flag = Arc::new(AtomicBool::new(false));
        let flag_bg = flag.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            flag_bg.store(true, Ordering::Release);
        });
        let mut spec2 = RunSpec::new(
            node,
            vec![
                "-e".to_owned(),
                "const chunk = 'y'.repeat(4096); while (true) { process.stdout.write(chunk); }".to_owned(),
            ],
            tmp.path().to_path_buf(),
        );
        spec2.timeout = Duration::from_secs(15);
        spec2.max_output_bytes = 4096;
        let out2 = run_command(&spec2, &|| flag.load(Ordering::Acquire)).unwrap();
        assert!(out2.canceled, "cancel flag must terminate continuous output");
        assert!(out2.duration_ms < 5000, "cancel took {}ms", out2.duration_ms);
    }

    #[cfg(windows)]
    #[test]
    fn windows_runner_rejects_newline_and_cmd_metachars_in_batch_args() {
        let tmp = tempfile::tempdir().unwrap();
        let bat = tmp.path().join("demo.cmd");
        std::fs::write(&bat, "@echo off\r\necho %1\r\n").unwrap();

        let bad_meta = RunSpec::new(
            bat.clone(),
            vec!["ok&calc.exe".to_owned()],
            tmp.path().to_path_buf(),
        );
        assert_eq!(run_command(&bad_meta, &|| false).unwrap_err(), "RUNNER_ARG_INVALID");

        let bad_nl = RunSpec::new(
            bat,
            vec!["line1\nline2".to_owned()],
            tmp.path().to_path_buf(),
        );
        assert_eq!(run_command(&bad_nl, &|| false).unwrap_err(), "RUNNER_ARG_INVALID");
    }
}
