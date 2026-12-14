use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use url::Url;

pub(super) const MAX_DOC_BYTES: usize = 512 * 1024;
pub(super) const MAX_DIFF_BYTES: usize = 256 * 1024;

#[cfg(windows)]
pub(super) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(super) fn ignored_dir(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "node_modules"
            | "target"
            | "dist"
            | "build"
            | "out"
            | ".next"
            | ".nuxt"
            | ".svelte-kit"
            | ".turbo"
            | ".cache"
            | ".parcel-cache"
            | "coverage"
            | "__pycache__"
            | ".venv"
            | "venv"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | "tmp"
    )
}

pub fn is_sensitive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let trimmed = lower.trim_start_matches('.');
    if lower == ".claude.json"
        || lower == ".env"
        || lower.starts_with(".env.")
        || trimmed == "auth.json"
        || trimmed == "credentials.json"
    {
        return true;
    }
    for prefix in ["env", "auth", "credential", "credentials", "token", "tokens", "secret", "secrets"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            if rest.is_empty() || matches!(rest.as_bytes()[0], b'.' | b'_' | b'-') {
                return true;
            }
        }
    }
    for ext in [".pem", ".key", ".pfx"] {
        if lower.ends_with(ext) {
            return true;
        }
    }
    lower.starts_with("id_rsa") || lower.starts_with("id_ed25519")
}

pub fn is_sensitive_path(rel_path: &str) -> bool {
    rel_path
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .any(|seg| seg == ".git" || is_sensitive_name(seg))
}

pub fn normalize_path(target: &Path) -> String {
    let resolved = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let mut s = resolved.to_string_lossy().to_string();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        s = format!(r"\\{unc}");
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    s = s.replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if cfg!(windows) {
        s.make_ascii_lowercase();
    }
    s
}

pub fn normalize_raw_path(raw: &str) -> String {
    normalize_path(Path::new(raw))
}

pub fn safe_resolve_inside(root: &Path, rel_path: &str, allow_dirs: bool) -> Result<PathBuf, String> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() || rel_path.contains('\0') {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let p = Path::new(trimmed);
    if p.is_absolute()
        || (trimmed.len() >= 2 && trimmed.as_bytes()[0].is_ascii_alphabetic() && trimmed.as_bytes()[1] == b':')
    {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let clean = trimmed.replace('\\', "/");
    let clean = clean.trim_start_matches('/');
    if clean.is_empty() || is_sensitive_path(clean) {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    for comp in Path::new(clean).components() {
        match comp {
            Component::Normal(_) => {}
            _ => return Err("PROJECT_PATH_REJECTED".to_owned()),
        }
    }
    let root_real = fs::canonicalize(root).map_err(|_| "PROJECT_NOT_FOUND".to_owned())?;
    let candidate = root_real.join(clean);
    let meta = fs::symlink_metadata(&candidate).map_err(|_| "PROJECT_PATH_REJECTED".to_owned())?;
    if meta.file_type().is_symlink() {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    if !allow_dirs && !meta.is_file() {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let full_real = fs::canonicalize(&candidate).map_err(|_| "PROJECT_PATH_REJECTED".to_owned())?;
    if !full_real.starts_with(&root_real) {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    Ok(full_real)
}

pub struct CliOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}


const DEFAULT_CLI_TIMEOUT_MS: u64 = 15_000;
const MAX_CLI_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

pub const SAFE_GIT_PREFIX: &[&str] = &[
    "-c",
    "core.fsmonitor=false",
    "-c",
    "diff.external=",
    "-c",
    "core.textconv=",
    "-c",
    "core.pager=cat",
    "-c",
    "protocol.file.allow=user",
];

fn resolve_trusted_bin(bin: &str) -> Option<PathBuf> {
    let p = Path::new(bin);
    if p.is_absolute() && p.is_file() {
        return Some(p.to_path_buf());
    }
    #[cfg(windows)]
    {
        if bin.eq_ignore_ascii_case("git") {
            for candidate in [
                r"C:\Program Files\Git\cmd\git.exe",
                r"C:\Program Files\Git\bin\git.exe",
                r"C:\Program Files (x86)\Git\cmd\git.exe",
            ] {
                let cp = Path::new(candidate);
                if cp.is_file() {
                    return Some(cp.to_path_buf());
                }
            }
        } else if bin.eq_ignore_ascii_case("gh") {
            for candidate in [
                r"C:\Program Files\GitHub CLI\gh.exe",
                r"C:\Program Files (x86)\GitHub CLI\gh.exe",
            ] {
                let cp = Path::new(candidate);
                if cp.is_file() {
                    return Some(cp.to_path_buf());
                }
            }
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            let exe_name = if bin.to_ascii_lowercase().ends_with(".exe") {
                bin.to_owned()
            } else {
                format!("{bin}.exe")
            };
            for dir in std::env::split_paths(&path_var) {
                if !dir.is_absolute() {
                    continue;
                }
                let candidate = dir.join(&exe_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                if !dir.is_absolute() {
                    continue;
                }
                let candidate = dir.join(bin);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
            let candidate = Path::new(dir).join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(windows)]
struct ProcessJobGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl ProcessJobGuard {
    fn create_and_assign(child: &std::process::Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        // SAFETY: Win32 Job Object handle creation & assignment for an owned live Child handle.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
            {
                CloseHandle(job);
                return None;
            }
            let proc_handle = child.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
            if AssignProcessToJobObject(job, proc_handle) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(Self(job))
        }
    }

    fn terminate(&self) {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        // SAFETY: `self.0` is an owned live Job Object handle.
        unsafe {
            TerminateJobObject(self.0, 1);
        }
    }
}

#[cfg(windows)]
impl Drop for ProcessJobGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        // SAFETY: `self.0` is closed exactly once on drop, reaping any lingering descendants.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn read_bounded_pipe<R: std::io::Read>(mut reader: R, cap: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() < cap {
                    let take = (cap - buf.len()).min(n);
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
        }
    }
    buf
}

pub(super) fn run_cli(bin: &str, args: &[&str], cwd: Option<&Path>) -> CliOutput {
    run_cli_bounded(bin, args, cwd, DEFAULT_CLI_TIMEOUT_MS, MAX_CLI_OUTPUT_BYTES)
}

pub fn run_git_safe(args: &[&str], cwd: Option<&Path>) -> CliOutput {
    run_git_safe_bounded(args, cwd, DEFAULT_CLI_TIMEOUT_MS, MAX_CLI_OUTPUT_BYTES)
}

pub fn run_git_safe_bounded(
    args: &[&str],
    cwd: Option<&Path>,
    timeout_ms: u64,
    max_bytes: usize,
) -> CliOutput {
    let mut full: Vec<&str> = Vec::with_capacity(SAFE_GIT_PREFIX.len() + args.len());
    full.extend_from_slice(SAFE_GIT_PREFIX);
    full.extend_from_slice(args);
    run_cli_bounded("git", &full, cwd, timeout_ms, max_bytes)
}

pub(super) fn run_cli_bounded(
    bin: &str,
    args: &[&str],
    cwd: Option<&Path>,
    timeout_ms: u64,
    max_bytes: usize,
) -> CliOutput {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    // Defense-in-depth: ensure no `git` invocation ever runs without SAFE_GIT_PREFIX isolation.
    if (bin.eq_ignore_ascii_case("git") || bin.eq_ignore_ascii_case("git.exe"))
        && !args.starts_with(SAFE_GIT_PREFIX)
    {
        return run_git_safe_bounded(args, cwd, timeout_ms, max_bytes);
    }

    let Some(exe) = resolve_trusted_bin(bin) else {
        return CliOutput {
            ok: false,
            stdout: String::new(),
            stderr: "BIN_NOT_FOUND".to_owned(),
        };
    };
    let mut cmd = Command::new(&exe);
    cmd.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = cmd.spawn() else {
        return CliOutput {
            ok: false,
            stdout: String::new(),
            stderr: String::new(),
        };
    };
    #[cfg(windows)]
    let mut job = ProcessJobGuard::create_and_assign(&child);
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_thread = std::thread::spawn(move || {
        stdout_pipe
            .map(|r| read_bounded_pipe(r, max_bytes))
            .unwrap_or_default()
    });
    let err_thread = std::thread::spawn(move || {
        stderr_pipe
            .map(|r| read_bounded_pipe(r, max_bytes.min(1024 * 1024)))
            .unwrap_or_default()
    });
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    #[cfg(windows)]
                    if let Some(j) = job.take() {
                        j.terminate();
                        drop(j);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(8));
            }
            Err(_) => {
                #[cfg(windows)]
                if let Some(j) = job.take() {
                    j.terminate();
                    drop(j);
                }
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    // Drop job handle before joining pipe threads so any detached grandchildren holding
    // inherited stdout/stderr handles are reaped and cannot deadlock join().
    #[cfg(windows)]
    drop(job);
    let stdout_bytes = out_thread.join().unwrap_or_default();
    let stderr_bytes = err_thread.join().unwrap_or_default();
    CliOutput {
        ok: !timed_out && status.is_some_and(|s| s.success()),
        stdout: String::from_utf8_lossy(&stdout_bytes).to_string(),
        stderr: if timed_out {
            "CLI_TIMEOUT".to_owned()
        } else {
            String::from_utf8_lossy(&stderr_bytes).to_string()
        },
    }
}

pub fn parse_git_remote_repo(remote_url: &str) -> Option<String> {
    let trimmed = remote_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") || lower.starts_with("http://") {
        let after_scheme = trimmed.split_once("://")?.1;
        let host_and_path = after_scheme.rsplit_once('@').map_or(after_scheme, |(_, rhs)| rhs);
        let (host, path) = host_and_path.split_once('/')?;
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path
    } else if let Some(path) = trimmed.strip_prefix("git@github.com:") {
        path
    } else if lower.starts_with("ssh://git@github.com/") {
        &trimmed["ssh://git@github.com/".len()..]
    } else {
        return None;
    };

    let clean = rest.trim_end_matches('/').strip_suffix(".git").unwrap_or(rest.trim_end_matches('/'));
    let mut parts = clean.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() || !valid_slug(owner) || !valid_slug(repo) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

pub fn is_safe_openable_url(raw: &str) -> Option<String> {
    if raw.len() > 2048 {
        return None;
    }
    let parsed = Url::parse(raw).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    if !parsed.host_str()?.eq_ignore_ascii_case("github.com") {
        return None;
    }
    Some(parsed.to_string())
}

pub(super) fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(super) fn file_mtime_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn worktree_id_for_path(project_id: &str, wt_path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{project_id}:{}", normalize_path(wt_path)).as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex[..16].to_owned()
}

pub fn project_id_for_key(key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("project:{key}").as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    hex[..20].to_owned()
}


pub(super) fn first_remote_url(root: &Path) -> Option<String> {
    let root_s = root.to_string_lossy();
    let origin = run_git_safe(&["-C", &root_s, "remote", "get-url", "origin"], Some(root));
    if origin.ok && !origin.stdout.trim().is_empty() {
        return Some(origin.stdout.trim().to_owned());
    }
    let all = run_git_safe(&["-C", &root_s, "remote", "-v"], Some(root));
    if all.ok {
        if let Some(first) = all.stdout.lines().find(|l| !l.trim().is_empty()) {
            if let Some(url) = first.split_whitespace().nth(1) {
                return Some(url.to_owned());
            }
        }
    }
    None
}

pub(super) fn valid_git_hash(hash: &str) -> bool {
    (4..=40).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_hexdigit())
}
