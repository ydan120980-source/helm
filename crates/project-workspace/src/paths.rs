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
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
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

pub(super) struct CliOutput {
    pub(super) ok: bool,
    pub(super) stdout: String,
    pub(super) stderr: String,
}


pub(super) fn run_cli(bin: &str, args: &[&str], cwd: Option<&Path>) -> CliOutput {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(out) => CliOutput {
            ok: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        },
        Err(_) => CliOutput {
            ok: false,
            stdout: String::new(),
            stderr: String::new(),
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
    let origin = run_cli("git", &["-C", &root_s, "remote", "get-url", "origin"], Some(root));
    if origin.ok && !origin.stdout.trim().is_empty() {
        return Some(origin.stdout.trim().to_owned());
    }
    let all = run_cli("git", &["-C", &root_s, "remote", "-v"], Some(root));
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
