use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    ffi::{OsStr, OsString},
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{
            CreateFileW, FileBasicInfo, GetFileInformationByHandleEx, FILE_ATTRIBUTE_NORMAL,
            FILE_BASIC_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            Console::{
                AttachConsole, FreeConsole, GetConsoleScreenBufferInfo, GetConsoleWindow,
                ReadConsoleOutputCharacterW, CONSOLE_SCREEN_BUFFER_INFO, COORD,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
                JobObjectBasicAccountingInformation, JobObjectBasicProcessIdList,
                JobObjectExtendedLimitInformation, QueryInformationJobObject,
                SetInformationJobObject, TerminateJobObject,
                JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_BASIC_PROCESS_ID_LIST,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            },
            Threading::{
                CreateProcessW, GetExitCodeProcess, GetProcessId, ResumeThread, TerminateProcess,
                WaitForSingleObject, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_SUSPENDED,
                CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT, PROCESS_INFORMATION,
                STARTUPINFOW,
            },
        },
    },
};

#[path = "windows_job_capture.rs"]
mod capture;
pub use capture::{JobOutput, LineSession};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobError {
    Invalid,
    BinaryUnavailable,
    BinaryChanged,
    HostUnavailable,
    CleanupUnconfirmed,
    Canceled,
    TimedOut,
    OutputLimit,
}

impl fmt::Display for JobError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Invalid => "JOB_REQUEST_INVALID",
            Self::BinaryUnavailable => "JOB_BINARY_UNAVAILABLE",
            Self::BinaryChanged => "JOB_BINARY_CHANGED",
            Self::HostUnavailable => "JOB_HOST_UNAVAILABLE",
            Self::CleanupUnconfirmed => "JOB_CLEANUP_UNCONFIRMED",
            Self::Canceled => "JOB_CANCELED",
            Self::TimedOut => "JOB_TIMEOUT",
            Self::OutputLimit => "JOB_OUTPUT_LIMIT",
        })
    }
}
impl std::error::Error for JobError {}

struct OwnedHandle(HANDLE);
// SAFETY: Windows job, process, and pipe HANDLEs are process-wide kernel objects
// (not thread-affine), and `OwnedHandle` enforces exclusive single ownership.
unsafe impl Send for OwnedHandle {}
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: Each guard receives one successful Win32 call's owned handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub struct ExecutablePin {
    executable: PathBuf,
    digest: [u8; 32],
}

impl ExecutablePin {
    pub fn from_sha256(path: &Path, sha256: &str) -> Result<Self, JobError> {
        if !local_path(path)
            || path
                .extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("exe"))
            || sha256.len() != 64
            || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(JobError::Invalid);
        }
        let mut digest = [0; 32];
        for (index, byte) in digest.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&sha256[index * 2..index * 2 + 2], 16)
                .map_err(|_| JobError::Invalid)?;
        }
        Ok(Self {
            executable: path.to_owned(),
            digest,
        })
    }

    pub fn sha256(&self) -> String {
        self.digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    pub fn new(path: &Path) -> Result<Self, JobError> {
        if !local_path(path)
            || path
                .extension()
                .is_none_or(|extension| !extension.eq_ignore_ascii_case("exe"))
        {
            return Err(JobError::BinaryUnavailable);
        }
        let (_, digest) = fingerprint(path).map_err(|_| JobError::BinaryUnavailable)?;
        Ok(Self {
            executable: path.to_owned(),
            digest,
        })
    }
}

fn local_path(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_))) && !path.components().any(|component| {
        matches!(component, Component::ParentDir | Component::CurDir)
            || matches!(component, Component::Normal(name) if name.to_string_lossy().contains(':'))
    })
}

fn reject_links(path: &Path) -> io::Result<()> {
    for parent in path.ancestors() {
        if fs::symlink_metadata(parent)?.file_attributes() & 0x400 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}

type FingerprintKey = (String, u64, i64, i64);

fn fingerprint_cache() -> &'static Mutex<HashMap<FingerprintKey, [u8; 32]>> {
    static CACHE: OnceLock<Mutex<HashMap<FingerprintKey, [u8; 32]>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ntfs_basic_times(file: &File) -> Option<(i64, i64)> {
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: `file` is an open file handle and `info` matches `FileBasicInfo` layout and size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileBasicInfo,
            (&mut info as *mut FILE_BASIC_INFO).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .is_ok();
    if ok && info.ChangeTime != 0 {
        Some((info.LastWriteTime, info.ChangeTime))
    } else {
        None
    }
}

fn fingerprint(path: &Path) -> io::Result<(File, [u8; 32])> {
    reject_links(path)?;
    // Keep the verified image open without FILE_SHARE_WRITE/DELETE until the
    // suspended process is created. Reject a reparse point at the file itself.
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(0x0020_0000)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.file_attributes() & 0x400 != 0
        || !(1..=1024 * 1024 * 1024).contains(&meta.len())
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let cache_key = ntfs_basic_times(&file).map(|(last_write, change_time)| {
        (
            path.to_string_lossy().to_ascii_lowercase(),
            meta.len(),
            last_write,
            change_time,
        )
    });
    if let Some(ref key) = cache_key {
        if let Ok(guard) = fingerprint_cache().lock() {
            if let Some(digest) = guard.get(key) {
                return Ok((file, *digest));
            }
        }
    }
    let mut hash = Sha256::new();
    let mut bytes = [0; 64 * 1024];
    loop {
        let count = file.read(&mut bytes)?;
        if count == 0 {
            break;
        }
        hash.update(&bytes[..count]);
    }
    let digest: [u8; 32] = hash.finalize().into();
    if let Some(key) = cache_key {
        if let Ok(mut guard) = fingerprint_cache().lock() {
            if guard.len() >= 32 {
                guard.clear();
            }
            guard.insert(key, digest);
        }
    }
    Ok((file, digest))
}

pub struct StartOptions<'a> {
    pub cwd: &'a Path,
    pub arguments: &'a [OsString],
    pub environment: &'a BTreeMap<OsString, OsString>,
}

pub struct JobProcess {
    job: OwnedHandle,
    process: OwnedHandle,
    _image_lease: File,
}

impl JobProcess {
    pub fn start(pin: &ExecutablePin, options: StartOptions<'_>) -> Result<Self, JobError> {
        Self::start_inner(pin, options, None, false)
    }

    pub fn start_lines(
        pin: &ExecutablePin,
        options: StartOptions<'_>,
    ) -> Result<LineSession, JobError> {
        LineSession::start(pin, options)
    }

    pub fn run(
        pin: &ExecutablePin,
        options: StartOptions<'_>,
        timeout: Duration,
        output_limit: usize,
        canceled: impl Fn() -> bool,
    ) -> Result<JobOutput, JobError> {
        capture::run(pin, options, timeout, output_limit, canceled)
    }

    /// Run the selected native CLI in its own visible console for an explicit login.
    /// No console I/O is captured or sent across the app bridge.
    pub fn run_console(
        pin: &ExecutablePin,
        options: StartOptions<'_>,
        timeout: Duration,
        canceled: impl Fn() -> bool,
    ) -> Result<u32, JobError> {
        Self::run_console_with_auth_handoff(pin, options, timeout, canceled, |_| {})
    }

    /// Run an explicit login console and, without exposing any console text across IPC,
    /// reconstruct a soft-wrapped Google OAuth authorization URL so the browser receives
    /// unbroken query parameters (`response_type=code`, `state`, `code_challenge`).
    pub fn run_console_with_auth_handoff(
        pin: &ExecutablePin,
        options: StartOptions<'_>,
        timeout: Duration,
        canceled: impl Fn() -> bool,
        mut on_auth_url: impl FnMut(&str),
    ) -> Result<u32, JobError> {
        if canceled() {
            return Err(JobError::Canceled);
        }
        if timeout.is_zero() || timeout > Duration::from_secs(900) {
            return Err(JobError::Invalid);
        }
        let job = Self::start_inner(pin, options, None, true)?;
        let root_pid = unsafe { GetProcessId(job.process.0) };
        let deadline = Instant::now() + timeout;
        let mut last_poll = Instant::now() - Duration::from_millis(100);
        let mut previous_url: Option<String> = None;
        let mut stable_since = Instant::now();
        let mut handed_off = false;
        let result = loop {
            if canceled() {
                break Err(JobError::Canceled);
            }
            let now = Instant::now();
            if !handed_off && now.duration_since(last_poll) >= Duration::from_millis(100) {
                last_poll = now;
                if let Some(url) =
                    read_job_console_rows(job.job.0, root_pid).and_then(|rows| extract_antigravity_auth_url(&rows))
                {
                    if previous_url.as_deref() == Some(url.as_str()) {
                        if now.duration_since(stable_since) >= Duration::from_millis(150) {
                            on_auth_url(&url);
                            handed_off = true;
                        }
                    } else {
                        previous_url = Some(url);
                        stable_since = now;
                    }
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break Err(JobError::TimedOut);
            }
            match job.wait(remaining.min(Duration::from_millis(50))) {
                Ok(Some(code)) => break Ok(code),
                Ok(None) => {}
                Err(error) => break Err(error),
            }
        };
        job.reap()?;
        result
    }

    fn reap(&self) -> Result<(), JobError> {
        if self.active()? != 0 {
            self.terminate()?;
            let deadline = Instant::now() + Duration::from_secs(3);
            while self.active()? != 0 {
                if Instant::now() >= deadline {
                    return Err(JobError::CleanupUnconfirmed);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Ok(())
    }

    fn start_inner(
        pin: &ExecutablePin,
        options: StartOptions<'_>,
        capture: Option<&capture::Capture>,
        console: bool,
    ) -> Result<Self, JobError> {
        if !local_path(options.cwd)
            || !options.cwd.is_dir()
            || reject_links(options.cwd).is_err()
            || options.arguments.len() > 64
            || options.environment.len() > 64
        {
            return Err(JobError::Invalid);
        }
        let executable = wide(pin.executable.as_os_str())?;
        let cwd = wide(options.cwd.as_os_str())?;
        let mut command = Vec::new();
        quote(pin.executable.as_os_str(), &mut command)?;
        for argument in options.arguments {
            command.push(b' ' as u16);
            quote(argument, &mut command)?;
        }
        if command.len() > 32_760 {
            return Err(JobError::Invalid);
        }
        command.push(0);
        let environment = environment_block(options.environment)?;
        let (image_lease, digest) =
            fingerprint(&pin.executable).map_err(|_| JobError::BinaryChanged)?;
        if digest != pin.digest {
            return Err(JobError::BinaryChanged);
        }
        // SAFETY: An unnamed job with default security attributes returns a
        // fresh, non-inheritable kernel handle, immediately placed in a guard.
        let job = OwnedHandle(
            unsafe { CreateJobObjectW(None, PCWSTR::null()) }
                .map_err(|_| JobError::HostUnavailable)?,
        );
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: Pointer and length refer to the initialized job-limit struct.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|_| JobError::HostUnavailable)?;
        let start = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let jobs = [job.0];
        let extended = if console {
            Some(capture::Startup::console(&jobs)?)
        } else {
            capture.map(|capture| capture.startup(&jobs)).transpose()?
        };
        let console_flags = if console {
            CREATE_NEW_CONSOLE
        } else {
            CREATE_NO_WINDOW
        };
        let mut flags = CREATE_SUSPENDED | console_flags | CREATE_UNICODE_ENVIRONMENT;
        let startup = if let Some(startup) = &extended {
            flags |= EXTENDED_STARTUPINFO_PRESENT;
            &startup.info.StartupInfo
        } else {
            &start
        };
        let mut output = PROCESS_INFORMATION::default();
        // SAFETY: Native arguments and explicit UTF-16 environment remain live
        // for the call. Capture lists only the intended pipe handles explicitly.
        // Its STARTUPINFOEXW outlives this call. The primary thread starts suspended.
        unsafe {
            CreateProcessW(
                PCWSTR(executable.as_ptr()),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                capture.is_some(),
                flags,
                Some(environment.as_ptr().cast()),
                PCWSTR(cwd.as_ptr()),
                startup,
                &mut output,
            )
        }
        .map_err(|_| JobError::HostUnavailable)?;
        let process = OwnedHandle(output.hProcess);
        let thread = OwnedHandle(output.hThread);
        // SAFETY: Both handles are valid and owned, and the process has not run.
        let assigned = if extended.is_some() {
            // Production runner receives the Job at creation, including if
            // the host dies before its first user-mode instruction resumes.
            let mut in_job = windows::core::BOOL::default();
            // SAFETY: Both guarded handles are valid and the output is writable.
            unsafe { IsProcessInJob(process.0, Some(job.0), &mut in_job) }.is_ok()
                && in_job.as_bool()
        } else {
            // SAFETY: Both guarded handles are valid and the process is suspended.
            unsafe { AssignProcessToJobObject(job.0, process.0) }.is_ok()
        };
        if !assigned {
            // SAFETY: An unassigned, still suspended process must be explicitly
            // terminated here because closing the job alone cannot contain it.
            unsafe {
                TerminateProcess(process.0, 1).map_err(|_| JobError::CleanupUnconfirmed)?;
                if WaitForSingleObject(process.0, 3_000) != WAIT_OBJECT_0 {
                    return Err(JobError::CleanupUnconfirmed);
                }
            }
            return Err(JobError::HostUnavailable);
        }
        // SAFETY: The primary thread belongs to the just-assigned process.
        if unsafe { ResumeThread(thread.0) } == u32::MAX {
            return Err(JobError::HostUnavailable);
        }
        Ok(Self {
            job,
            process,
            _image_lease: image_lease,
        })
    }

    pub fn active(&self) -> Result<u32, JobError> {
        let mut stats = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: The job handle is still owned and stats is valid writable memory.
        unsafe {
            QueryInformationJobObject(
                Some(self.job.0),
                JobObjectBasicAccountingInformation,
                (&mut stats as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )
        }
        .map_err(|_| JobError::CleanupUnconfirmed)?;
        Ok(stats.ActiveProcesses)
    }

    pub fn wait(&self, timeout: Duration) -> Result<Option<u32>, JobError> {
        let ms = timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32;
        // SAFETY: Both APIs borrow the owned process handle while it is live.
        unsafe {
            let result = WaitForSingleObject(self.process.0, ms);
            if result == WAIT_TIMEOUT {
                return Ok(None);
            }
            if result != WAIT_OBJECT_0 {
                return Err(JobError::CleanupUnconfirmed);
            }
            let mut code = 0;
            GetExitCodeProcess(self.process.0, &mut code)
                .map_err(|_| JobError::CleanupUnconfirmed)?;
            Ok(Some(code))
        }
    }

    pub fn terminate(&self) -> Result<(), JobError> {
        // SAFETY: Termination is scoped to this newly created, owned job.
        unsafe { TerminateJobObject(self.job.0, 1) }.map_err(|_| JobError::CleanupUnconfirmed)
    }
}

fn wide(value: &OsStr) -> Result<Vec<u16>, JobError> {
    let mut text: Vec<_> = value.encode_wide().collect();
    if text.contains(&0) {
        return Err(JobError::Invalid);
    }
    text.push(0);
    Ok(text)
}

fn quote(value: &OsStr, out: &mut Vec<u16>) -> Result<(), JobError> {
    let slash = u16::from(b'\\');
    let quote = u16::from(b'"');
    let mut slashes = 0;
    out.push(quote);
    for unit in value.encode_wide() {
        if unit == 0 || out.len() + slashes > 32_760 {
            return Err(JobError::Invalid);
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

fn environment_block(environment: &BTreeMap<OsString, OsString>) -> Result<Vec<u16>, JobError> {
    let mut entries = BTreeMap::new();
    for (name, value) in environment {
        let name = name
            .to_str()
            .filter(|key| {
                key.as_bytes()
                    .first()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
                    && key
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            })
            .ok_or(JobError::Invalid)?;
        if entries
            .insert(name.to_ascii_uppercase(), (name, value))
            .is_some()
        {
            return Err(JobError::Invalid);
        }
    }
    let mut result = Vec::new();
    for (_, (name, value)) in entries {
        result.extend(name.encode_utf16());
        result.push(u16::from(b'='));
        result.extend(wide(value)?);
        if result.len() > 65_536 {
            return Err(JobError::Invalid);
        }
    }
    if result.is_empty() {
        result.push(0);
    }
    result.push(0);
    Ok(result)
}

const MAX_AUTH_URL_BYTES: usize = 16_350;
const BOX_BORDERS: &[char] = &['│', '┃', '║', '|'];

fn is_uri_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b':' | b'/' | b'?' | b'&' | b'=' | b'%' | b'.' | b'_' | b'~' | b'+' | b'!' | b'$'
                | b'(' | b')' | b'*' | b';' | b',' | b'[' | b']' | b'@' | b'-' | b'#'
        )
}

fn is_token_param_value(value: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'~' | b'%'))
}

fn strip_row_chrome(row: &str) -> &str {
    let mut trimmed = row.trim();
    loop {
        let next = trimmed.trim_matches(BOX_BORDERS).trim();
        if next.len() == trimmed.len() {
            return next;
        }
        trimmed = next;
    }
}

fn validate_google_oauth_url(candidate: &str) -> bool {
    if !candidate.starts_with("https://accounts.google.com/")
        || candidate.len() > MAX_AUTH_URL_BYTES
        || !candidate.bytes().all(is_uri_byte)
    {
        return false;
    }
    let Some((_, tail)) = candidate.split_once('?') else {
        return false;
    };
    let query = tail.split('#').next().unwrap_or(tail);
    let mut has_response_type = false;
    let mut has_state = false;
    let mut has_code_challenge = false;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        match key {
            "response_type" if value == "code" => has_response_type = true,
            "state" if is_token_param_value(value, 16, 512) => has_state = true,
            "code_challenge" if is_token_param_value(value, 43, 128) => has_code_challenge = true,
            _ => {}
        }
    }
    has_response_type && has_state && has_code_challenge
}

/// Rejoins a soft-wrapped Google OAuth authorization URL from console buffer rows
/// without retaining or returning surrounding console text.
pub(crate) fn extract_antigravity_auth_url(rows: &[String]) -> Option<String> {
    let mut latest: Option<String> = None;
    for start in 0..rows.len() {
        let clean = strip_row_chrome(&rows[start]);
        let Some(offset) = clean.find("https://accounts.google.com/") else {
            continue;
        };
        let Some(first) = clean[offset..].split_whitespace().next() else {
            continue;
        };
        if !first.bytes().all(is_uri_byte) {
            continue;
        }
        let mut address = String::from(first);
        // Only rejoin continuation rows if the URL was not already terminated by inline prose.
        if first.len() == clean[offset..].len() {
            for row in &rows[start + 1..] {
                let piece = strip_row_chrome(row);
                if piece.is_empty()
                    || piece.starts_with("https://")
                    || piece.starts_with("http://")
                    || !piece.bytes().all(is_uri_byte)
                {
                    break;
                }
                if address.len() + piece.len() > MAX_AUTH_URL_BYTES {
                    break;
                }
                address.push_str(piece);
            }
        }
        if validate_google_oauth_url(&address) {
            latest = Some(address);
        }
    }
    latest
}

#[repr(C)]
struct JobProcessIdList {
    header: JOBOBJECT_BASIC_PROCESS_ID_LIST,
    extra: [usize; 63],
}

impl Default for JobProcessIdList {
    fn default() -> Self {
        Self {
            header: JOBOBJECT_BASIC_PROCESS_ID_LIST::default(),
            extra: [0; 63],
        }
    }
}

struct ConsoleAttachment;
impl Drop for ConsoleAttachment {
    fn drop(&mut self) {
        // SAFETY: Releases this thread's transient attachment to the child console.
        unsafe {
            let _ = FreeConsole();
        }
    }
}

fn read_job_console_rows(job: HANDLE, root_pid: u32) -> Option<Vec<String>> {
    // Only attach when running as a windowless GUI host; never detach a test runner console.
    // SAFETY: Read-only Win32 query on the current process's console association.
    if !unsafe { GetConsoleWindow() }.0.is_null() {
        return None;
    }
    let mut pids = Vec::new();
    let mut list = JobProcessIdList::default();
    // SAFETY: `list` is properly aligned and sized for up to 64 process IDs.
    if unsafe {
        QueryInformationJobObject(
            Some(job),
            JobObjectBasicProcessIdList,
            (&mut list as *mut JobProcessIdList).cast(),
            size_of::<JobProcessIdList>() as u32,
            None,
        )
    }
    .is_ok()
    {
        let count = (list.header.NumberOfProcessIdsInList as usize).min(64);
        if count > 0 {
            pids.push(list.header.ProcessIdList[0] as u32);
            for slot in &list.extra[..count - 1] {
                pids.push(*slot as u32);
            }
        }
    }
    if root_pid != 0 && !pids.contains(&root_pid) {
        pids.push(root_pid);
    }
    for pid in pids {
        if pid == 0 {
            continue;
        }
        if let Some(rows) = read_process_console_rows(pid) {
            return Some(rows);
        }
    }
    None
}

fn read_process_console_rows(pid: u32) -> Option<Vec<String>> {
    // SAFETY: Process runs without a console (`GetConsoleWindow()` is null); attach briefly and
    // always detach via `ConsoleAttachment`.
    unsafe {
        let _ = FreeConsole();
        if AttachConsole(pid).is_err() {
            return None;
        }
    }
    let _guard = ConsoleAttachment;
    // SAFETY: Opening `"CONOUT$"` for read-only shared inspection on the attached console.
    let raw_screen = unsafe {
        CreateFileW(
            w!("CONOUT$"),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok()?;
    if raw_screen == INVALID_HANDLE_VALUE {
        return None;
    }
    let screen = OwnedHandle(raw_screen);
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    // SAFETY: `screen.0` is an open console output handle and `info` is stack-allocated.
    unsafe { GetConsoleScreenBufferInfo(screen.0, &mut info) }.ok()?;
    if info.dwSize.X <= 0 || info.dwSize.Y <= 0 {
        return None;
    }
    let width = info.dwSize.X as usize;
    let last_row = info
        .dwCursorPosition
        .Y
        .max(info.srWindow.Bottom)
        .clamp(0, info.dwSize.Y - 1);
    let max_rows = (32_768 / width).max(1).min(i16::MAX as usize) as i16;
    let start_row = (last_row - max_rows + 1).max(0);
    let row_count = (last_row - start_row + 1).max(1) as usize;
    let mut buffer = vec![0u16; row_count.saturating_mul(width).min(32_768)];
    let mut chars_read = 0_u32;
    // SAFETY: Reads at most `buffer.len()` UTF-16 code units starting at column 0 of `start_row`.
    unsafe {
        ReadConsoleOutputCharacterW(
            screen.0,
            &mut buffer,
            COORD { X: 0, Y: start_row },
            &mut chars_read,
        )
    }
    .ok()?;
    let read_len = (chars_read as usize).min(buffer.len());
    Some(
        buffer[..read_len]
            .chunks(width)
            .map(String::from_utf16_lossy)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::extract_antigravity_auth_url;

    #[test]
    fn rejoins_soft_wrapped_google_oauth_url_from_console_rows() {
        let rows = vec![
            "Open the following URL in your browser to sign in:".to_owned(),
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=test-client".to_owned(),
            "&redirect_uri=http%3A%2F%2F127.0.0.1%3A51234%2Fcallback".to_owned(),
            "&response_type=code&scope=openid%20email".to_owned(),
            "&state=synthetic_state_value_0123456789".to_owned(),
            "&code_challenge=ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefg".to_owned(),
            "&code_challenge_method=S256".to_owned(),
            String::new(),
            "Waiting for authentication...".to_owned(),
        ];
        let joined = extract_antigravity_auth_url(&rows).expect("complete oauth url");
        assert!(joined.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(joined.contains("&response_type=code&"));
        assert!(joined.contains("&state=synthetic_state_value_0123456789&"));
        assert!(joined.contains("&code_challenge=ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefg&"));
        assert!(joined.ends_with("&code_challenge_method=S256"));
    }

    #[test]
    fn rejoins_tui_box_bordered_google_oauth_url_and_rejects_truncated_urls() {
        let rows = vec![
            "│ Please authenticate via browser:                                       │".to_owned(),
            "│   https://accounts.google.com/o/oauth2/v2/auth?client_id=box-client    │".to_owned(),
            "│   &response_type=code&state=box_state_0123456789abcdef                 │".to_owned(),
            "│   &code_challenge=box_challenge_0123456789abcdefghijklmnopqrstuvwxyz   │".to_owned(),
        ];
        let joined = extract_antigravity_auth_url(&rows).expect("boxed oauth url");
        assert!(joined.contains("client_id=box-client&response_type=code"));

        let truncated = vec![
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=missing-params".to_owned(),
        ];
        assert_eq!(extract_antigravity_auth_url(&truncated), None);

        let wrong_origin = vec![
            "https://evil.example.test/auth?response_type=code&state=0123456789abcdef&code_challenge=ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefg".to_owned(),
        ];
        assert_eq!(extract_antigravity_auth_url(&wrong_origin), None);
    }
}
