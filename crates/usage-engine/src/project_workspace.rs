use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use url::Url;

const MAX_DOC_BYTES: usize = 512 * 1024;
const MAX_DIFF_BYTES: usize = 256 * 1024;
const MAX_TREE_DEPTH: usize = 3;
const MAX_TREE_NODES: usize = 120;
const MAX_MD_DEPTH: usize = 4;
const MAX_MD_FILES: usize = 120;
const MAX_LANG_FILES: usize = 4000;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn ignored_dir(name: &str) -> bool {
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

struct CliOutput {
    ok: bool,
    stdout: String,
    stderr: String,
}

fn run_cli(bin: &str, args: &[&str], cwd: Option<&Path>) -> CliOutput {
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

pub fn git_common_dir_fast(dir: &Path) -> (bool, Option<String>) {
    if !dir.is_dir() {
        return (false, None);
    }
    let mut cur: Option<&Path> = Some(dir);
    for _ in 0..32 {
        let Some(c) = cur else { break };
        let dot_git = c.join(".git");
        if let Ok(meta) = fs::symlink_metadata(&dot_git) {
            if meta.is_dir() {
                let common_file = dot_git.join("commondir");
                if common_file.is_file() {
                    if let Ok(rel) = fs::read_to_string(&common_file) {
                        let rel = rel.trim();
                        if !rel.is_empty() {
                            let target = dot_git.join(rel);
                            if target.is_dir() {
                                return (true, Some(normalize_path(&target)));
                            }
                        }
                    }
                }
                return (true, Some(normalize_path(&dot_git)));
            }
            if meta.is_file() {
                if let Ok(text) = fs::read_to_string(&dot_git) {
                    if let Some(first_line) = text.lines().next() {
                        let trimmed = first_line.trim();
                        if trimmed.len() > 7 && trimmed[..7].eq_ignore_ascii_case("gitdir:") {
                            let raw_git = trimmed[7..].trim();
                            if !raw_git.is_empty() {
                                let git_dir = if Path::new(raw_git).is_absolute() {
                                    PathBuf::from(raw_git)
                                } else {
                                    c.join(raw_git)
                                };
                                let common_file = git_dir.join("commondir");
                                if common_file.is_file() {
                                    if let Ok(rel) = fs::read_to_string(&common_file) {
                                        let rel = rel.trim();
                                        if !rel.is_empty() {
                                            let common_target = git_dir.join(rel);
                                            if common_target.is_dir() {
                                                return (true, Some(normalize_path(&common_target)));
                                            }
                                        }
                                    }
                                }
                                if git_dir.is_dir() {
                                    return (true, Some(normalize_path(&git_dir)));
                                }
                            }
                        }
                    }
                }
                return (true, None);
            }
        }
        cur = c.parent();
    }
    (false, None)
}

pub fn git_common_dir(dir: &Path) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    let (found_dot_git, fast) = git_common_dir_fast(dir);
    if let Some(cd) = fast {
        return Some(cd);
    }
    if !found_dot_git {
        return None;
    }
    let dir_str = dir.to_string_lossy();
    let res = run_cli(
        "git",
        &["-C", &dir_str, "rev-parse", "--path-format=absolute", "--git-common-dir"],
        Some(dir),
    );
    let raw = if res.ok && !res.stdout.trim().is_empty() {
        res.stdout.trim().to_owned()
    } else {
        let fallback = run_cli("git", &["-C", &dir_str, "rev-parse", "--git-common-dir"], Some(dir));
        if !fallback.ok || fallback.stdout.trim().is_empty() {
            return None;
        }
        fallback.stdout.trim().to_owned()
    };
    let abs = if Path::new(&raw).is_absolute() {
        PathBuf::from(&raw)
    } else {
        dir.join(&raw)
    };
    Some(normalize_path(&abs))
}

pub struct FastGitSummary {
    pub root: PathBuf,
    pub branch: Option<String>,
    pub remote_repo: Option<String>,
    pub worktrees_by_id: HashMap<String, PathBuf>,
    pub worktree_paths: Vec<String>,
    pub worktree_count: usize,
    pub has_linked_worktrees: bool,
    pub state_stamp: u64,
}

pub fn fast_git_summary(common_dir: &str, fallback_root: &Path, project_id: &str) -> Option<FastGitSummary> {
    let common_path = Path::new(common_dir);
    if !common_path.is_dir() {
        return None;
    }
    let mut main_root = fallback_root.to_path_buf();
    if common_path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(".git"))
    {
        if let Some(parent) = common_path.parent() {
            if parent.is_dir() {
                main_root = parent.to_path_buf();
            }
        }
    }

    let branch = fs::read_to_string(common_path.join("HEAD"))
        .ok()
        .and_then(|text| {
            let trimmed = text.trim();
            trimmed
                .strip_prefix("ref:")
                .map(str::trim)
                .and_then(|r| r.strip_prefix("refs/heads/"))
                .map(|b| b.trim().to_owned())
        });

    let remote_repo = fs::read_to_string(common_path.join("config"))
        .ok()
        .and_then(|cfg| {
            for line in cfg.lines() {
                let t = line.trim();
                if let Some(rest) = t.strip_prefix("url") {
                    let rest = rest.trim_start();
                    if let Some(url) = rest.strip_prefix('=') {
                        if let Some(repo) = parse_git_remote_repo(url.trim()) {
                            return Some(repo);
                        }
                    }
                }
            }
            None
        });

    let mut worktrees_by_id = HashMap::new();
    let mut worktree_paths = Vec::new();
    let main_id = worktree_id_for_path(project_id, &main_root);
    worktrees_by_id.insert(main_id, main_root.clone());
    worktree_paths.push(main_root.to_string_lossy().to_string());

    let wt_dir = common_path.join("worktrees");
    let mut has_linked_worktrees = false;
    if wt_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&wt_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let gitdir_file = p.join("gitdir");
                let Ok(raw) = fs::read_to_string(&gitdir_file) else {
                    continue;
                };
                let raw = raw.trim();
                if raw.is_empty() {
                    continue;
                }
                let resolved_git = if Path::new(raw).is_absolute() {
                    PathBuf::from(raw)
                } else {
                    p.join(raw)
                };
                let wt_root = if resolved_git
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(".git"))
                {
                    resolved_git.parent().map_or(resolved_git.clone(), Path::to_path_buf)
                } else {
                    resolved_git
                };
                if wt_root.is_dir() {
                    has_linked_worktrees = true;
                    let wt_id = worktree_id_for_path(project_id, &wt_root);
                    if !worktrees_by_id.contains_key(&wt_id) {
                        worktree_paths.push(wt_root.to_string_lossy().to_string());
                        worktrees_by_id.insert(wt_id, wt_root);
                    }
                }
            }
        }
    }

    let mut state_stamp = 0u64;
    for name in ["HEAD", "index", "packed-refs"] {
        if let Ok(meta) = fs::symlink_metadata(common_path.join(name)) {
            state_stamp = state_stamp.max(file_mtime_ms(&meta));
        }
    }

    let worktree_count = worktree_paths.len();
    Some(FastGitSummary {
        root: main_root,
        branch,
        remote_repo,
        worktrees_by_id,
        worktree_paths,
        worktree_count,
        has_linked_worktrees,
        state_stamp,
    })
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

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn file_mtime_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn ext_language(name: &str) -> Option<&'static str> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "ts" | "mts" | "cts" => Some("TypeScript"),
        "tsx" => Some("TSX"),
        "js" | "mjs" | "cjs" => Some("JavaScript"),
        "jsx" => Some("JSX"),
        "rs" => Some("Rust"),
        "py" => Some("Python"),
        "go" => Some("Go"),
        "css" | "scss" | "less" => Some("CSS"),
        "html" | "htm" => Some("HTML"),
        "md" | "mdx" => Some("Markdown"),
        "json" => Some("JSON"),
        "toml" | "yaml" | "yml" => Some("Config"),
        "ps1" | "sh" | "bat" => Some("Shell"),
        "sql" => Some("SQL"),
        _ => None,
    }
}

fn categorize_doc(rel_path: &str) -> &'static str {
    let base = Path::new(rel_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_uppercase();
    let upper_rel = rel_path.to_ascii_uppercase();
    if base == "README.MD" || base.starts_with("README.") {
        "readme"
    } else if base.starts_with("CHANGELOG") {
        "changelog"
    } else if matches!(
        base.as_str(),
        "AGENTS.MD" | "CLAUDE.MD" | "CONTRIBUTING.MD" | "SECURITY.MD"
    ) {
        "guide"
    } else if ["PLAN", "ROADMAP", "TODO", "HANDOFF", "AUDIT", "RESULTS", "MIGRATION"]
        .iter()
        .any(|kw| upper_rel.contains(kw))
    {
        "plan"
    } else {
        "doc"
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProjectStackItem {
    pub name: String,
    pub category: &'static str,
    pub version: Option<String>,
    pub source: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDirNode {
    pub name: String,
    pub path: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<ProjectDirNode>>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDocEntry {
    pub path: String,
    pub name: String,
    pub category: &'static str,
    pub size_bytes: u64,
    pub mtime_ms: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DetectedResultRef {
    pub path: String,
    pub name: String,
    pub mtime_ms: u64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTestSuite {
    pub runner: String,
    pub command: String,
    pub script_name: String,
    pub test_files_count: usize,
    pub detected_results: Vec<DetectedResultRef>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LanguageStat {
    pub name: String,
    pub files: usize,
    pub share: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectOverview {
    pub project_id: String,
    pub name: String,
    pub root: String,
    pub description: Option<String>,
    pub stack: Vec<ProjectStackItem>,
    pub languages: Vec<LanguageStat>,
    pub tree: Vec<ProjectDirNode>,
    pub docs: Vec<ProjectDocEntry>,
    pub plans: Vec<ProjectDocEntry>,
    pub tests: Vec<ProjectTestSuite>,
    pub total_files: usize,
    pub scanned_at: String,
}

fn count_immediate_files(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            !e.file_type().map_or(true, |t| t.is_symlink())
                && !ignored_dir(&name)
                && !is_sensitive_name(&name)
        })
        .count()
}

fn walk_tree(dir: &Path, depth: usize, rel_prefix: &str, nodes: &mut usize) -> Vec<ProjectDirNode> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut list: Vec<_> = entries.flatten().collect();
    list.sort_by(|a, b| {
        let ad = a.file_type().map_or(false, |t| t.is_dir());
        let bd = b.file_type().map_or(false, |t| t.is_dir());
        bd.cmp(&ad).then_with(|| a.file_name().cmp(&b.file_name()))
    });
    let mut out = Vec::new();
    for entry in list {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if ignored_dir(&name) || is_sensitive_name(&name) {
            continue;
        }
        if name.starts_with('.') && name != ".github" {
            continue;
        }
        let rel = if rel_prefix.is_empty() {
            name.clone()
        } else {
            format!("{rel_prefix}/{name}")
        };
        if ft.is_dir() {
            if *nodes >= MAX_TREE_NODES {
                continue;
            }
            *nodes += 1;
            let full = entry.path();
            let children = if depth < MAX_TREE_DEPTH {
                Some(walk_tree(&full, depth + 1, &rel, nodes))
            } else {
                None
            };
            out.push(ProjectDirNode {
                name,
                path: rel,
                kind: "dir",
                file_count: Some(count_immediate_files(&full)),
                children,
            });
        } else if ft.is_file() && depth <= 2 && *nodes < MAX_TREE_NODES {
            *nodes += 1;
            out.push(ProjectDirNode {
                name,
                path: rel,
                kind: "file",
                file_count: None,
                children: None,
            });
        }
    }
    out
}

fn is_test_filename(lower: &str) -> bool {
    lower.contains(".test.")
        || lower.contains(".spec.")
        || lower.ends_with("_test.rs")
        || lower.ends_with("_test.go")
        || (lower.starts_with("test_") && lower.ends_with(".py"))
}

fn scan_stats_and_docs(
    dir: &Path,
    depth: usize,
    rel_prefix: &str,
    total_files: &mut usize,
    test_files: &mut usize,
    lang_counts: &mut HashMap<&'static str, usize>,
    docs: &mut Vec<ProjectDocEntry>,
    results: &mut Vec<DetectedResultRef>,
) {
    if *total_files >= MAX_LANG_FILES && docs.len() >= MAX_MD_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if ignored_dir(&name) || is_sensitive_name(&name) {
            continue;
        }
        if name.starts_with('.') && name != ".github" {
            continue;
        }
        let rel = if rel_prefix.is_empty() {
            name.clone()
        } else {
            format!("{rel_prefix}/{name}")
        };
        if ft.is_dir() {
            if depth < 6 {
                scan_stats_and_docs(
                    &entry.path(),
                    depth + 1,
                    &rel,
                    total_files,
                    test_files,
                    lang_counts,
                    docs,
                    results,
                );
            }
        } else if ft.is_file() {
            let lower = name.to_ascii_lowercase();
            if *total_files < MAX_LANG_FILES {
                *total_files += 1;
                if let Some(lang) = ext_language(&name) {
                    *lang_counts.entry(lang).or_insert(0) += 1;
                }
                if is_test_filename(&lower) {
                    *test_files += 1;
                }
            }
            if depth <= MAX_MD_DEPTH
                && docs.len() < MAX_MD_FILES
                && (lower.ends_with(".md") || lower.ends_with(".mdx"))
            {
                if let Ok(meta) = entry.metadata() {
                    let mtime_ms = file_mtime_ms(&meta);
                    let category = categorize_doc(&rel);
                    docs.push(ProjectDocEntry {
                        path: rel.clone(),
                        name: name.clone(),
                        category,
                        size_bytes: meta.len(),
                        mtime_ms,
                    });
                    let upper = name.to_ascii_uppercase();
                    if upper.contains("RESULTS")
                        || upper.contains("AUDIT_REPORT")
                        || upper.contains("ACCEPTANCE")
                        || upper.contains("VERIF")
                    {
                        results.push(DetectedResultRef {
                            path: rel,
                            name,
                            mtime_ms,
                        });
                    }
                }
            }
        }
    }
}

fn detect_stack_pkg(
    pkg: &Value,
    source_label: &str,
    add_item: &mut dyn FnMut(&str, &'static str, Option<String>, &str),
) {
    let mut deps: BTreeMap<String, Option<String>> = BTreeMap::new();
    for section in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(obj) = pkg.get(section).and_then(Value::as_object) {
            for (k, v) in obj {
                deps.entry(k.clone())
                    .or_insert_with(|| v.as_str().map(str::to_owned));
            }
        }
    }
    let ver = |name: &str| deps.get(name).cloned().flatten();
    let has = |name: &str| deps.contains_key(name);

    if has("typescript") {
        add_item("TypeScript", "language", ver("typescript"), source_label);
    }
    if has("electron") {
        add_item("Electron", "runtime", ver("electron"), source_label);
    }
    if has("@tauri-apps/api") || has("@tauri-apps/cli") {
        add_item(
            "Tauri",
            "runtime",
            ver("@tauri-apps/api").or_else(|| ver("@tauri-apps/cli")),
            source_label,
        );
    }
    for (pkg_name, label) in [
        ("react", "React"),
        ("next", "Next.js"),
        ("vue", "Vue"),
        ("svelte", "Svelte"),
        ("express", "Express"),
        ("fastify", "Fastify"),
    ] {
        if has(pkg_name) {
            add_item(label, "framework", ver(pkg_name), source_label);
        }
    }
    if has("tailwindcss") || has("@tailwindcss/vite") || has("@tailwindcss/postcss") {
        add_item(
            "Tailwind CSS",
            "ui",
            ver("tailwindcss").or_else(|| ver("@tailwindcss/vite")),
            source_label,
        );
    }
    if deps.keys().any(|k| k.starts_with("@radix-ui/")) {
        add_item("Radix UI", "ui", None, source_label);
    }
    if deps.keys().any(|k| k.starts_with("@base-ui/")) {
        add_item("Base UI", "ui", ver("@base-ui/react"), source_label);
    }
    if has("@tabler/icons-react") {
        add_item("Tabler Icons", "ui", ver("@tabler/icons-react"), source_label);
    }
    if has("lucide-react") || has("lucide") {
        add_item(
            "Lucide Icons",
            "ui",
            ver("lucide-react").or_else(|| ver("lucide")),
            source_label,
        );
    }
    if has("motion") || has("framer-motion") {
        add_item(
            "Motion",
            "ui",
            ver("motion").or_else(|| ver("framer-motion")),
            source_label,
        );
    }
    if has("antd") {
        add_item("Ant Design", "ui", ver("antd"), source_label);
    }
    if has("@mui/material") {
        add_item("Material UI", "ui", ver("@mui/material"), source_label);
    }
    if has("echarts") || has("recharts") {
        add_item(
            if has("echarts") { "ECharts" } else { "Recharts" },
            "ui",
            ver("echarts").or_else(|| ver("recharts")),
            source_label,
        );
    }
    if has("class-variance-authority") || has("clsx") {
        add_item("CVA / clsx", "ui", ver("class-variance-authority"), source_label);
    }
    for (pkg_name, label, cat) in [
        ("vite", "Vite", "build"),
        ("electron-builder", "electron-builder", "build"),
        ("eslint", "ESLint", "build"),
        ("vitest", "Vitest", "test"),
        ("jest", "Jest", "test"),
        ("playwright", "Playwright", "test"),
        ("@playwright/test", "Playwright", "test"),
        ("mocha", "Mocha", "test"),
    ] {
        if has(pkg_name) {
            add_item(label, cat, ver(pkg_name), source_label);
        }
    }
}

pub fn inspect_project_overview(root: &Path, project_id: &str) -> Result<ProjectOverview, String> {
    if !root.is_dir() {
        return Err("PROJECT_NOT_FOUND".to_owned());
    }
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("project")
        .to_owned();

    let mut stack_map: BTreeMap<String, ProjectStackItem> = BTreeMap::new();
    let mut stack_order: Vec<String> = Vec::new();
    let mut add_item = |item_name: &str, category: &'static str, version: Option<String>, source: &str| {
        let key = format!("{category}:{}", item_name.to_ascii_lowercase());
        if !stack_map.contains_key(&key) {
            stack_order.push(key.clone());
            stack_map.insert(
                key,
                ProjectStackItem {
                    name: item_name.to_owned(),
                    category,
                    version,
                    source: source.to_owned(),
                },
            );
        }
    };

    let mut tree_nodes = 0;
    let tree = walk_tree(root, 1, "", &mut tree_nodes);

    let mut total_files = 0;
    let mut test_files_count = 0;
    let mut lang_counts: HashMap<&'static str, usize> = HashMap::new();
    let mut docs = Vec::new();
    let mut detected_results = Vec::new();
    scan_stats_and_docs(
        root,
        0,
        "",
        &mut total_files,
        &mut test_files_count,
        &mut lang_counts,
        &mut docs,
        &mut detected_results,
    );

    let mut description = None;
    let mut tests = Vec::new();

    for rel_pkg in ["package.json", "ui/package.json", "frontend/package.json", "app/package.json"] {
        let pkg_path = root.join(rel_pkg);
        let Ok(raw) = fs::read_to_string(&pkg_path) else {
            continue;
        };
        let Ok(pkg) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if rel_pkg == "package.json" {
            if let Some(desc) = pkg.get("description").and_then(Value::as_str).map(str::trim) {
                if !desc.is_empty() {
                    description = Some(desc.to_owned());
                }
            }
        }
        detect_stack_pkg(&pkg, rel_pkg, &mut add_item);
        if rel_pkg == "package.json" {
            if let Some(scripts) = pkg.get("scripts").and_then(Value::as_object) {
                for (script_name, cmd_val) in scripts {
                    let Some(cmd) = cmd_val.as_str() else {
                        continue;
                    };
                    let lower_s = script_name.to_ascii_lowercase();
                    if lower_s.starts_with("test")
                        || lower_s.starts_with("verify")
                        || lower_s.starts_with("lint")
                        || lower_s.starts_with("typecheck")
                        || lower_s.starts_with("pricing:check")
                        || lower_s.starts_with("audit:")
                        || lower_s.starts_with("governance")
                    {
                        let runner = if cmd.contains("node --test") {
                            "Node Test Runner"
                        } else if cmd.contains("vitest") {
                            "Vitest"
                        } else if cmd.contains("jest") {
                            "Jest"
                        } else if cmd.contains("playwright") {
                            "Playwright"
                        } else if cmd.contains("eslint") {
                            "ESLint"
                        } else if cmd.contains("tsc") {
                            "TypeScript"
                        } else {
                            "npm script"
                        };
                        tests.push(ProjectTestSuite {
                            runner: runner.to_owned(),
                            command: format!("npm run {script_name}"),
                            script_name: script_name.clone(),
                            test_files_count,
                            detected_results: detected_results.iter().take(8).cloned().collect(),
                        });
                    }
                }
            }
        }
    }

    if root.join("ui/src/vendor/fluid").exists() || root.join("ui/components.json").exists() {
        add_item("Fluid Functionalism", "ui", None, "ui/src/vendor/fluid");
    }
    if root.join("src-tauri/tauri.conf.json").exists() || root.join("src-tauri/Cargo.toml").exists() {
        add_item("Tauri", "runtime", Some("v2".to_owned()), "src-tauri/Cargo.toml");
    }
    if let Ok(cargo_text) = fs::read_to_string(root.join("Cargo.toml")) {
        add_item("Rust", "language", None, "Cargo.toml");
        if cargo_text.contains("[workspace]") {
            add_item("Cargo Workspace", "build", None, "Cargo.toml");
        }
        tests.push(ProjectTestSuite {
            runner: "Cargo Test".to_owned(),
            command: "cargo test".to_owned(),
            script_name: "cargo test".to_owned(),
            test_files_count,
            detected_results: detected_results.iter().take(8).cloned().collect(),
        });
    }
    if root.join("pyproject.toml").exists() || root.join("requirements.txt").exists() {
        add_item("Python", "language", None, "pyproject.toml");
    }
    if root.join("go.mod").exists() {
        add_item("Go", "language", None, "go.mod");
    }

    let lang_total: usize = lang_counts.values().copied().sum::<usize>().max(1);
    let mut lang_entries: Vec<(&'static str, usize)> = lang_counts.into_iter().collect();
    lang_entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let languages: Vec<LanguageStat> = lang_entries
        .into_iter()
        .take(8)
        .map(|(lang, files)| LanguageStat {
            name: lang.to_owned(),
            files,
            share: ((files as f64 / lang_total as f64) * 1000.0).round() / 1000.0,
        })
        .collect();
    for lang in languages.iter().take(4) {
        if matches!(lang.name.as_str(), "TypeScript" | "JavaScript" | "Rust" | "Python" | "Go") {
            add_item(&lang.name, "language", None, "source scan");
        }
    }

    let cat_rank = |cat: &str| match cat {
        "readme" => 0u8,
        "guide" => 1,
        "plan" => 2,
        "changelog" => 3,
        _ => 4,
    };
    docs.sort_by(|a, b| cat_rank(a.category).cmp(&cat_rank(b.category)).then_with(|| a.path.cmp(&b.path)));
    let plans: Vec<ProjectDocEntry> = docs
        .iter()
        .filter(|d| matches!(d.category, "plan" | "guide"))
        .cloned()
        .collect();

    tests.truncate(16);
    let stack = stack_order
        .into_iter()
        .filter_map(|k| stack_map.remove(&k))
        .collect();

    Ok(ProjectOverview {
        project_id: project_id.to_owned(),
        name,
        root: root.to_string_lossy().to_string(),
        description,
        stack,
        languages,
        tree,
        docs,
        plans,
        tests,
        total_files,
        scanned_at: now_iso(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDocContent {
    pub path: String,
    pub name: String,
    pub content: String,
    pub truncated: bool,
    pub size_bytes: u64,
}

pub fn read_project_doc(root: &Path, rel_path: &str) -> Result<ProjectDocContent, String> {
    let full = safe_resolve_inside(root, rel_path, false)?;
    let lower = full
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !matches!(lower.as_str(), "md" | "mdx" | "txt") {
        return Err("PROJECT_DOC_UNAVAILABLE".to_owned());
    }
    let meta = fs::metadata(&full).map_err(|_| "PROJECT_DOC_UNAVAILABLE".to_owned())?;
    let mut handle = File::open(&full).map_err(|_| "PROJECT_DOC_UNAVAILABLE".to_owned())?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_DOC_BYTES));
    handle
        .by_ref()
        .take(MAX_DOC_BYTES as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "PROJECT_DOC_UNAVAILABLE".to_owned())?;
    Ok(ProjectDocContent {
        path: rel_path.replace('\\', "/"),
        name: full
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("doc.md")
            .to_owned(),
        content: String::from_utf8_lossy(&buf).to_string(),
        truncated: meta.len() > MAX_DOC_BYTES as u64,
        size_bytes: meta.len(),
    })
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktreeInfo {
    pub id: String,
    pub path: String,
    pub name: String,
    pub branch: Option<String>,
    pub head: String,
    pub detached: bool,
    pub is_main: bool,
    pub locked: bool,
    pub prunable: bool,
    pub dirty_files: Vec<String>,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub untracked_count: usize,
    pub unmerged_files: Vec<String>,
    pub ahead: usize,
    pub behind: usize,
    pub base_changed_files: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktreeConflict {
    pub kind: &'static str,
    pub severity: &'static str,
    pub summary: String,
    pub files: Vec<String>,
    pub worktree_ids: Vec<String>,
    pub branches: Vec<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitBranchInfo {
    pub name: String,
    pub short_name: String,
    pub remote: bool,
    pub current: bool,
    pub head: String,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub worktree_id: Option<String>,
    pub last_commit_at: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitTagInfo {
    pub name: String,
    pub head: String,
    pub date: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitStashInfo {
    pub r#ref: String,
    pub message: String,
    pub branch: Option<String>,
    pub date: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitRefBadge {
    pub kind: &'static str,
    pub label: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitEdge {
    pub from: usize,
    pub to: usize,
    pub color: usize,
    pub kind: &'static str,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitNode {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub subject: String,
    pub refs: Vec<GitCommitRefBadge>,
    pub lane: usize,
    pub lanes_before: usize,
    pub lanes_after: usize,
    pub edges: Vec<GitCommitEdge>,
    pub color: usize,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GitWorkingFile {
    pub path: String,
    pub status: &'static str,
    pub staged: bool,
    pub unstaged: bool,
    pub added: usize,
    pub removed: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitState {
    pub is_git: bool,
    pub project_id: String,
    pub active_worktree_id: Option<String>,
    pub base_branch: Option<String>,
    pub remote_url: Option<String>,
    pub remote_repo: Option<String>,
    pub worktrees: Vec<GitWorktreeInfo>,
    pub conflicts: Vec<GitWorktreeConflict>,
    pub branches: Vec<GitBranchInfo>,
    pub tags: Vec<GitTagInfo>,
    pub stashes: Vec<GitStashInfo>,
    pub commits: Vec<GitCommitNode>,
    pub changes: Vec<GitWorkingFile>,
    pub fetched_at: String,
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

struct ParsedWorktree {
    path: PathBuf,
    head: String,
    branch: Option<String>,
    detached: bool,
    bare: bool,
    locked: bool,
    prunable: bool,
}

fn parse_worktree_list(output: &str) -> Vec<ParsedWorktree> {
    let mut entries = Vec::new();
    let mut current: Option<ParsedWorktree> = None;
    for raw in output.lines() {
        let line = raw.trim_end();
        if line.is_empty() {
            if let Some(wt) = current.take() {
                entries.push(wt);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("worktree ") {
            if let Some(wt) = current.take() {
                entries.push(wt);
            }
            current = Some(ParsedWorktree {
                path: PathBuf::from(rest.trim()),
                head: String::new(),
                branch: None,
                detached: false,
                bare: false,
                locked: false,
                prunable: false,
            });
        } else if let Some(wt) = current.as_mut() {
            if let Some(h) = line.strip_prefix("HEAD ") {
                wt.head = h.trim().to_owned();
            } else if let Some(b) = line.strip_prefix("branch ") {
                wt.branch = Some(
                    b.trim()
                        .strip_prefix("refs/heads/")
                        .unwrap_or(b.trim())
                        .to_owned(),
                );
            } else if line == "detached" {
                wt.detached = true;
            } else if line == "bare" {
                wt.bare = true;
            } else if line == "locked" || line.starts_with("locked ") {
                wt.locked = true;
            } else if line == "prunable" || line.starts_with("prunable ") {
                wt.prunable = true;
            }
        }
    }
    if let Some(wt) = current {
        entries.push(wt);
    }
    entries
}

struct ParsedStatus {
    branch: Option<String>,
    ahead: usize,
    behind: usize,
    staged_count: usize,
    unstaged_count: usize,
    untracked_count: usize,
    dirty_files: Vec<String>,
    unmerged_files: Vec<String>,
    items: Vec<GitWorkingFile>,
}

fn parse_track_number(text: &str, keyword: &str) -> usize {
    let Some(pos) = text.find(keyword) else {
        return 0;
    };
    let digits: String = text[pos + keyword.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().unwrap_or(0)
}

fn parse_porcelain_status(output: &str) -> ParsedStatus {
    let mut branch = None;
    let mut ahead = 0;
    let mut behind = 0;
    let mut staged_count = 0;
    let mut unstaged_count = 0;
    let mut untracked_count = 0;
    let mut dirty_files = Vec::new();
    let mut unmerged_files = Vec::new();
    let mut items = Vec::new();

    for line in output.lines() {
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix("## ") {
            ahead = parse_track_number(header, "ahead ");
            behind = parse_track_number(header, "behind ");
            let br_part = header.split("...").next().unwrap_or("").trim();
            if !br_part.starts_with("No commits yet") && !br_part.starts_with("HEAD") && !br_part.is_empty() {
                branch = Some(br_part.to_owned());
            }
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let bytes = line.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let raw_path = &line[3..];
        let path_part = raw_path
            .rsplit_once(" -> ")
            .map_or(raw_path, |(_, rhs)| rhs)
            .trim_matches('"')
            .to_owned();
        dirty_files.push(path_part.clone());

        let is_unmerged = x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D');
        let is_untracked = x == '?' && y == '?';
        if is_unmerged {
            unmerged_files.push(path_part.clone());
        }
        if is_untracked {
            untracked_count += 1;
        } else {
            if x != ' ' {
                staged_count += 1;
            }
            if y != ' ' {
                unstaged_count += 1;
            }
        }
        let status = if is_unmerged {
            "unmerged"
        } else if is_untracked {
            "untracked"
        } else if x == 'A' || y == 'A' {
            "add"
        } else if x == 'D' || y == 'D' {
            "delete"
        } else if x == 'R' || y == 'R' {
            "rename"
        } else {
            "edit"
        };
        items.push(GitWorkingFile {
            path: path_part,
            status,
            staged: !is_untracked && x != ' ',
            unstaged: !is_untracked && y != ' ',
            added: 0,
            removed: 0,
        });
    }

    ParsedStatus {
        branch,
        ahead,
        behind,
        staged_count,
        unstaged_count,
        untracked_count,
        dirty_files,
        unmerged_files,
        items,
    }
}

pub fn detect_worktree_conflicts(
    worktrees: &[GitWorktreeInfo],
    base_branch: Option<&str>,
) -> Vec<GitWorktreeConflict> {
    let mut conflicts = Vec::new();
    for wt in worktrees {
        if !wt.unmerged_files.is_empty() {
            conflicts.push(GitWorktreeConflict {
                kind: "unmerged",
                severity: "error",
                summary: format!(
                    "工作树「{}」存在 {} 个未解决的合并冲突文件",
                    wt.name,
                    wt.unmerged_files.len()
                ),
                files: wt.unmerged_files.iter().take(30).cloned().collect(),
                worktree_ids: vec![wt.id.clone()],
                branches: wt.branch.iter().cloned().collect(),
            });
        }
    }

    let mut dirty_owners: HashMap<&str, Vec<&GitWorktreeInfo>> = HashMap::new();
    for wt in worktrees {
        for file in &wt.dirty_files {
            dirty_owners.entry(file.as_str()).or_default().push(wt);
        }
    }
    let mut dirty_groups: BTreeMap<String, (Vec<&GitWorktreeInfo>, Vec<String>)> = BTreeMap::new();
    for (file, owners) in dirty_owners {
        if owners.len() < 2 {
            continue;
        }
        let mut ids: Vec<&str> = owners.iter().map(|w| w.id.as_str()).collect();
        ids.sort();
        let key = ids.join("|");
        let entry = dirty_groups
            .entry(key)
            .or_insert_with(|| (owners.clone(), Vec::new()));
        entry.1.push(file.to_owned());
    }
    for (owners, mut files) in dirty_groups.into_values() {
        files.sort();
        let names: Vec<String> = owners
            .iter()
            .map(|o| o.branch.clone().unwrap_or_else(|| o.name.clone()))
            .collect();
        conflicts.push(GitWorktreeConflict {
            kind: "dirty-overlap",
            severity: "error",
            summary: format!("{} 正在同时修改 {} 个相同文件", names.join(" 与 "), files.len()),
            files: files.into_iter().take(40).collect(),
            worktree_ids: owners.iter().map(|o| o.id.clone()).collect(),
            branches: owners
                .iter()
                .map(|o| o.branch.clone().unwrap_or_else(|| "(detached)".to_owned()))
                .collect(),
        });
    }

    let mut branch_owners: HashMap<&str, Vec<&GitWorktreeInfo>> = HashMap::new();
    for wt in worktrees {
        let Some(ref br) = wt.branch else {
            continue;
        };
        if Some(br.as_str()) == base_branch {
            continue;
        }
        for file in &wt.base_changed_files {
            branch_owners.entry(file.as_str()).or_default().push(wt);
        }
    }
    let mut branch_groups: BTreeMap<String, (Vec<&GitWorktreeInfo>, Vec<String>)> = BTreeMap::new();
    for (file, owners) in branch_owners {
        if owners.len() < 2 {
            continue;
        }
        let mut ids: Vec<&str> = owners.iter().map(|w| w.id.as_str()).collect();
        ids.sort();
        let key = ids.join("|");
        let entry = branch_groups
            .entry(key)
            .or_insert_with(|| (owners.clone(), Vec::new()));
        entry.1.push(file.to_owned());
    }
    for (owners, mut files) in branch_groups.into_values() {
        files.sort();
        let names: Vec<String> = owners
            .iter()
            .map(|o| o.branch.clone().unwrap_or_else(|| o.name.clone()))
            .collect();
        conflicts.push(GitWorktreeConflict {
            kind: "branch-overlap",
            severity: "warning",
            summary: format!(
                "分支 {} 相对 {} 修改了 {} 个重叠文件（合并时可能冲突）",
                names.join(" 与 "),
                base_branch.unwrap_or("基准分支"),
                files.len()
            ),
            files: files.into_iter().take(40).collect(),
            worktree_ids: owners.iter().map(|o| o.id.clone()).collect(),
            branches: owners
                .iter()
                .map(|o| o.branch.clone().unwrap_or_else(|| o.name.clone()))
                .collect(),
        });
    }

    for wt in worktrees {
        if wt.detached && !wt.dirty_files.is_empty() {
            conflicts.push(GitWorktreeConflict {
                kind: "detached",
                severity: "warning",
                summary: format!(
                    "工作树「{}」处于游离 HEAD 且有 {} 个未提交改动",
                    wt.name,
                    wt.dirty_files.len()
                ),
                files: wt.dirty_files.iter().take(20).cloned().collect(),
                worktree_ids: vec![wt.id.clone()],
                branches: Vec::new(),
            });
        }
        if wt.ahead > 0 && wt.behind > 0 {
            conflicts.push(GitWorktreeConflict {
                kind: "diverged",
                severity: "warning",
                summary: format!(
                    "工作树「{}」({}) 与上游分叉：领先 {}、落后 {}",
                    wt.name,
                    wt.branch.as_deref().unwrap_or("HEAD"),
                    wt.ahead,
                    wt.behind
                ),
                files: Vec::new(),
                worktree_ids: vec![wt.id.clone()],
                branches: wt.branch.iter().cloned().collect(),
            });
        }
    }
    conflicts
}

pub struct RawCommitInput {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub subject: String,
    pub refs: Vec<GitCommitRefBadge>,
}

pub fn layout_commit_graph(raw: Vec<RawCommitInput>) -> Vec<GitCommitNode> {
    let mut active: Vec<Option<String>> = Vec::new();
    let mut lane_colors: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(raw.len());

    for commit in raw {
        let lane = if let Some(idx) = active.iter().position(|x| x.as_deref() == Some(&commit.hash)) {
            idx
        } else if let Some(idx) = active.iter().position(|x| x.is_none()) {
            active[idx] = Some(commit.hash.clone());
            idx
        } else {
            active.push(Some(commit.hash.clone()));
            active.len() - 1
        };

        let lanes_before = active.len().max(lane + 1);
        let color = *lane_colors.entry(commit.hash.clone()).or_insert(lane % 8);
        let mut edges = Vec::new();
        let mut next = active.clone();

        for (i, slot) in active.iter().enumerate() {
            if slot.as_deref() == Some(&commit.hash) {
                next[i] = None;
                if i != lane {
                    let c = *lane_colors.get(&commit.hash).unwrap_or(&(i % 8));
                    edges.push(GitCommitEdge {
                        from: i,
                        to: lane,
                        color: c,
                        kind: "merge",
                    });
                }
            }
        }

        if let Some(p0) = commit.parents.first() {
            if let Some(existing0) = next.iter().position(|x| x.as_deref() == Some(p0.as_str())) {
                edges.push(GitCommitEdge {
                    from: lane,
                    to: existing0,
                    color,
                    kind: "branch",
                });
            } else {
                next[lane] = Some(p0.clone());
                lane_colors.entry(p0.clone()).or_insert(color);
                edges.push(GitCommitEdge {
                    from: lane,
                    to: lane,
                    color,
                    kind: "straight",
                });
            }
            for pm in commit.parents.iter().skip(1) {
                if let Some(existing_m) = next.iter().position(|x| x.as_deref() == Some(pm.as_str())) {
                    let p_color = *lane_colors.get(pm).unwrap_or(&(existing_m % 8));
                    edges.push(GitCommitEdge {
                        from: lane,
                        to: existing_m,
                        color: p_color,
                        kind: "merge",
                    });
                } else {
                    let target = if let Some(idx) = next.iter().position(|x| x.is_none()) {
                        next[idx] = Some(pm.clone());
                        idx
                    } else {
                        next.push(Some(pm.clone()));
                        next.len() - 1
                    };
                    let p_color = *lane_colors.entry(pm.clone()).or_insert(target % 8);
                    edges.push(GitCommitEdge {
                        from: lane,
                        to: target,
                        color: p_color,
                        kind: "merge",
                    });
                }
            }
        }

        for (i, slot) in active.iter().enumerate() {
            if let Some(ref h) = slot {
                if h != &commit.hash {
                    let c = *lane_colors.get(h).unwrap_or(&(i % 8));
                    edges.push(GitCommitEdge {
                        from: i,
                        to: i,
                        color: c,
                        kind: "straight",
                    });
                }
            }
        }

        while matches!(next.last(), Some(None)) {
            next.pop();
        }
        let lanes_after = next.len().max(1);
        active = next;

        out.push(GitCommitNode {
            hash: commit.hash,
            short_hash: commit.short_hash,
            parents: commit.parents,
            author: commit.author,
            email: commit.email,
            date: commit.date,
            subject: commit.subject,
            refs: commit.refs,
            lane,
            lanes_before,
            lanes_after,
            edges,
            color,
        });
    }
    out
}

fn parse_refs_decoration(raw_refs: &str) -> Vec<GitCommitRefBadge> {
    let mut badges = Vec::new();
    for part in raw_refs.split(',') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(br) = token.strip_prefix("HEAD -> ") {
            badges.push(GitCommitRefBadge {
                kind: "head",
                label: "HEAD".to_owned(),
            });
            badges.push(GitCommitRefBadge {
                kind: "branch",
                label: br.trim().to_owned(),
            });
        } else if token == "HEAD" {
            badges.push(GitCommitRefBadge {
                kind: "head",
                label: "HEAD".to_owned(),
            });
        } else if let Some(tag) = token.strip_prefix("tag: ") {
            badges.push(GitCommitRefBadge {
                kind: "tag",
                label: tag.trim().to_owned(),
            });
        } else if token.contains('/') {
            badges.push(GitCommitRefBadge {
                kind: "remote",
                label: token.to_owned(),
            });
        } else {
            badges.push(GitCommitRefBadge {
                kind: "branch",
                label: token.to_owned(),
            });
        }
    }
    badges
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GitInspectOptions {
    pub worktree_id: Option<String>,
    pub branch: Option<String>,
    pub query: Option<String>,
    pub limit: Option<usize>,
}

fn first_remote_url(root: &Path) -> Option<String> {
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

pub fn inspect_project_git(root: &Path, project_id: &str, opts: &GitInspectOptions) -> GitState {
    if git_common_dir(root).is_none() {
        return GitState {
            is_git: false,
            project_id: project_id.to_owned(),
            active_worktree_id: None,
            base_branch: None,
            remote_url: None,
            remote_repo: None,
            worktrees: Vec::new(),
            conflicts: Vec::new(),
            branches: Vec::new(),
            tags: Vec::new(),
            stashes: Vec::new(),
            commits: Vec::new(),
            changes: Vec::new(),
            fetched_at: now_iso(),
        };
    }

    let root_s = root.to_string_lossy();
    let wt_res = run_cli("git", &["-C", &root_s, "worktree", "list", "--porcelain"], Some(root));
    let br_res = run_cli(
        "git",
        &[
            "-C",
            &root_s,
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname)\x1f%(refname:short)\x1f%(objectname)\x1f%(upstream:short)\x1f%(upstream:track)\x1f%(committerdate:iso-strict)",
            "refs/heads",
            "refs/remotes",
        ],
        Some(root),
    );
    let tag_res = run_cli(
        "git",
        &[
            "-C",
            &root_s,
            "for-each-ref",
            "--sort=-creatordate",
            "--format=%(refname:short)\x1f%(objectname)\x1f%(creatordate:iso-strict)",
            "refs/tags",
        ],
        Some(root),
    );
    let stash_res = run_cli(
        "git",
        &["-C", &root_s, "stash", "list", "--format=%gd\x1f%s\x1f%aI"],
        Some(root),
    );
    let remote_url = first_remote_url(root);
    let remote_repo = remote_url.as_deref().and_then(parse_git_remote_repo);

    let mut local_branches = BTreeSet::new();
    let mut branches = Vec::new();
    if br_res.ok {
        for line in br_res.stdout.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\x1f').collect();
            let full_ref = *parts.first().unwrap_or(&"");
            let short_name = *parts.get(1).unwrap_or(&"");
            if full_ref.is_empty() || short_name == "origin/HEAD" || full_ref.ends_with("/HEAD") {
                continue;
            }
            let remote = full_ref.starts_with("refs/remotes/");
            if !remote {
                local_branches.insert(short_name.to_owned());
            }
            let track = *parts.get(4).unwrap_or(&"");
            branches.push(GitBranchInfo {
                name: full_ref.to_owned(),
                short_name: short_name.to_owned(),
                remote,
                current: false,
                head: (*parts.get(2).unwrap_or(&"")).to_owned(),
                upstream: parts
                    .get(3)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                ahead: parse_track_number(track, "ahead "),
                behind: parse_track_number(track, "behind "),
                worktree_id: None,
                last_commit_at: parts
                    .get(5)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
        }
    }

    let base_branch = ["main", "master", "develop"]
        .into_iter()
        .find(|b| local_branches.contains(*b))
        .map(str::to_owned)
        .or_else(|| local_branches.iter().next().cloned());

    let parsed_wts = if wt_res.ok {
        parse_worktree_list(&wt_res.stdout)
    } else {
        vec![ParsedWorktree {
            path: root.to_path_buf(),
            head: String::new(),
            branch: None,
            detached: false,
            bare: false,
            locked: false,
            prunable: false,
        }]
    };

    let mut worktrees = Vec::new();
    let mut items_by_wt: HashMap<String, Vec<GitWorkingFile>> = HashMap::new();
    for (index, wt) in parsed_wts.into_iter().filter(|w| !w.bare).enumerate() {
        let id = worktree_id_for_path(project_id, &wt.path);
        let exists = wt.path.exists();
        let wt_s = wt.path.to_string_lossy();
        let mut st = ParsedStatus {
            branch: wt.branch.clone(),
            ahead: 0,
            behind: 0,
            staged_count: 0,
            unstaged_count: 0,
            untracked_count: 0,
            dirty_files: Vec::new(),
            unmerged_files: Vec::new(),
            items: Vec::new(),
        };
        let mut base_changed_files = Vec::new();
        if exists {
            let st_res = run_cli(
                "git",
                &["-C", &wt_s, "-c", "core.quotepath=false", "status", "--porcelain=v1", "-b", "-uall"],
                Some(&wt.path),
            );
            if st_res.ok {
                st = parse_porcelain_status(&st_res.stdout);
                if st.items.len() > 500 {
                    st.items.truncate(500);
                }
                if st.dirty_files.len() > 500 {
                    st.dirty_files.truncate(500);
                }
            }
            let effective_branch = st.branch.clone().or_else(|| wt.branch.clone());
            if let (Some(ref base), Some(ref cur)) = (&base_branch, &effective_branch) {
                if cur != base {
                    let spec = format!("{base}...HEAD");
                    let diff_res = run_cli(
                        "git",
                        &["-C", &wt_s, "-c", "core.quotepath=false", "diff", "--name-only", &spec],
                        Some(&wt.path),
                    );
                    if diff_res.ok {
                        base_changed_files = diff_res
                            .stdout
                            .lines()
                            .filter(|l| !l.is_empty())
                            .take(200)
                            .map(str::to_owned)
                            .collect();
                    }
                }
            }
        }
        items_by_wt.insert(id.clone(), st.items);
        worktrees.push(GitWorktreeInfo {
            id,
            path: wt.path.to_string_lossy().to_string(),
            name: wt
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("worktree")
                .to_owned(),
            branch: st.branch.or(wt.branch),
            head: wt.head,
            detached: wt.detached,
            is_main: index == 0,
            locked: wt.locked,
            prunable: wt.prunable || !exists,
            dirty_files: st.dirty_files,
            staged_count: st.staged_count,
            unstaged_count: st.unstaged_count,
            untracked_count: st.untracked_count,
            unmerged_files: st.unmerged_files,
            ahead: st.ahead,
            behind: st.behind,
            base_changed_files,
        });
    }

    let root_norm = normalize_path(root);
    let active_wt_idx = opts
        .worktree_id
        .as_deref()
        .and_then(|id| worktrees.iter().position(|w| w.id == id))
        .or_else(|| worktrees.iter().position(|w| normalize_raw_path(&w.path) == root_norm))
        .or_else(|| (!worktrees.is_empty()).then_some(0));

    let active_wt_id = active_wt_idx.map(|i| worktrees[i].id.clone());
    let active_wt_branch = active_wt_idx.and_then(|i| worktrees[i].branch.clone());
    let active_wt_path = active_wt_idx
        .map(|i| PathBuf::from(&worktrees[i].path))
        .unwrap_or_else(|| root.to_path_buf());

    for br in &mut branches {
        if !br.remote {
            br.worktree_id = worktrees
                .iter()
                .find(|w| w.branch.as_deref() == Some(br.short_name.as_str()))
                .map(|w| w.id.clone());
            br.current = active_wt_branch.as_deref() == Some(br.short_name.as_str());
        }
    }

    let mut changes = active_wt_id
        .as_deref()
        .and_then(|id| items_by_wt.remove(id))
        .unwrap_or_default();
    if !changes.is_empty() && active_wt_path.is_dir() {
        let wt_s = active_wt_path.to_string_lossy();
        let u_stat = run_cli(
            "git",
            &["-C", &wt_s, "-c", "core.quotepath=false", "diff", "--numstat"],
            Some(&active_wt_path),
        );
        let s_stat = run_cli(
            "git",
            &["-C", &wt_s, "-c", "core.quotepath=false", "diff", "--cached", "--numstat"],
            Some(&active_wt_path),
        );
        let mut stats: HashMap<String, (usize, usize)> = HashMap::new();
        for res in [u_stat, s_stat] {
            if !res.ok {
                continue;
            }
            for line in res.stdout.lines() {
                let mut cols = line.splitn(3, '\t');
                let (Some(a), Some(r), Some(p)) = (cols.next(), cols.next(), cols.next()) else {
                    continue;
                };
                let entry = stats.entry(p.to_owned()).or_insert((0, 0));
                entry.0 += a.parse::<usize>().unwrap_or(0);
                entry.1 += r.parse::<usize>().unwrap_or(0);
            }
        }
        let mut untracked_counted = 0usize;
        for item in &mut changes {
            if let Some((a, r)) = stats.get(&item.path) {
                item.added = *a;
                item.removed = *r;
            } else if item.status == "untracked" && untracked_counted < 80 {
                untracked_counted += 1;
                if let Ok(abs) = safe_resolve_inside(&active_wt_path, &item.path, false) {
                    if let Ok(meta) = fs::metadata(&abs) {
                        if meta.len() <= MAX_DIFF_BYTES as u64 {
                            if let Ok(bytes) = fs::read(&abs) {
                                if !bytes.contains(&0) {
                                    let count = bytes.iter().filter(|&&b| b == b'\n').count()
                                        + usize::from(!bytes.is_empty() && *bytes.last().unwrap_or(&b'\n') != b'\n');
                                    item.added = count;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let conflicts = detect_worktree_conflicts(&worktrees, base_branch.as_deref());

    let mut tags = Vec::new();
    if tag_res.ok {
        for line in tag_res.stdout.lines().take(60) {
            if line.trim().is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\x1f').collect();
            let name = *parts.first().unwrap_or(&"");
            if name.is_empty() {
                continue;
            }
            tags.push(GitTagInfo {
                name: name.to_owned(),
                head: (*parts.get(1).unwrap_or(&"")).to_owned(),
                date: parts.get(2).filter(|s| !s.is_empty()).map(|s| (*s).to_owned()),
            });
        }
    }

    let mut stashes = Vec::new();
    if stash_res.ok {
        for line in stash_res.stdout.lines().take(40) {
            if line.trim().is_empty() {
                continue;
            }
            let parts: Vec<&str> = line.split('\x1f').collect();
            let r = *parts.first().unwrap_or(&"stash@{0}");
            let msg = *parts.get(1).unwrap_or(&"");
            let date = parts.get(2).filter(|s| !s.is_empty()).map(|s| (*s).to_owned());
            let (branch, clean_msg) = msg
                .strip_prefix("WIP on ")
                .or_else(|| msg.strip_prefix("On "))
                .and_then(|rest| rest.split_once(':'))
                .map(|(b, m)| (Some(b.trim().to_owned()), m.trim().to_owned()))
                .unwrap_or((None, msg.to_owned()));
            stashes.push(GitStashInfo {
                r#ref: r.to_owned(),
                message: clean_msg,
                branch,
                date,
            });
        }
    }

    let limit = opts.limit.unwrap_or(120).clamp(20, 300);
    let max_flag = format!("--max-count={limit}");
    let active_s = active_wt_path.to_string_lossy().to_string();
    let mut log_args = vec![
        "-C",
        active_s.as_str(),
        "log",
        "--date-order",
        max_flag.as_str(),
        "--format=%H\x1f%h\x1f%P\x1f%an\x1f%ae\x1f%aI\x1f%s\x1f%D\x1e",
    ];
    let branch_owned = opts
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .map(str::to_owned);
    if let Some(ref b) = branch_owned {
        log_args.push(b.as_str());
    } else {
        log_args.push("--all");
    }
    let query_trimmed = opts.query.as_deref().map(str::trim).unwrap_or("");
    let is_hash_query = (4..=40).contains(&query_trimmed.len())
        && query_trimmed.bytes().all(|b| b.is_ascii_hexdigit());
    let grep_flag = (!query_trimmed.is_empty() && !is_hash_query).then(|| format!("--grep={query_trimmed}"));
    if let Some(ref gf) = grep_flag {
        log_args.push("--fixed-strings");
        log_args.push(gf.as_str());
    }

    let log_res = run_cli("git", &log_args, Some(&active_wt_path));
    let mut wt_heads: HashMap<&str, Vec<&str>> = HashMap::new();
    for wt in &worktrees {
        if !wt.head.is_empty() {
            wt_heads.entry(wt.head.as_str()).or_default().push(wt.name.as_str());
        }
    }
    let mut raw_commits = Vec::new();
    let q_lower = query_trimmed.to_ascii_lowercase();
    if log_res.ok {
        for chunk in log_res.stdout.split('\x1e') {
            let cleaned = chunk.trim_start();
            if cleaned.is_empty() {
                continue;
            }
            let parts: Vec<&str> = cleaned.split('\x1f').collect();
            let hash = *parts.first().unwrap_or(&"");
            if hash.is_empty() {
                continue;
            }
            let subject = *parts.get(6).unwrap_or(&"");
            if is_hash_query
                && !hash.to_ascii_lowercase().starts_with(&q_lower)
                && !subject.to_ascii_lowercase().contains(&q_lower)
            {
                continue;
            }
            let mut refs = parse_refs_decoration(*parts.get(7).unwrap_or(&""));
            if let Some(wt_names) = wt_heads.get(hash) {
                for wn in wt_names {
                    refs.push(GitCommitRefBadge {
                        kind: "worktree",
                        label: format!("wt:{wn}"),
                    });
                }
            }
            let short_hash = *parts.get(1).unwrap_or(&"");
            raw_commits.push(RawCommitInput {
                hash: hash.to_owned(),
                short_hash: if short_hash.is_empty() {
                    hash.chars().take(7).collect()
                } else {
                    short_hash.to_owned()
                },
                parents: parts
                    .get(2)
                    .unwrap_or(&"")
                    .split_whitespace()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect(),
                author: (*parts.get(3).unwrap_or(&"")).to_owned(),
                email: (*parts.get(4).unwrap_or(&"")).to_owned(),
                date: (*parts.get(5).unwrap_or(&"")).to_owned(),
                subject: subject.to_owned(),
                refs,
            });
        }
    }
    let commits = layout_commit_graph(raw_commits);

    GitState {
        is_git: true,
        project_id: project_id.to_owned(),
        active_worktree_id: active_wt_id,
        base_branch,
        remote_url,
        remote_repo,
        worktrees,
        conflicts,
        branches,
        tags,
        stashes,
        commits,
        changes,
        fetched_at: now_iso(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitFileStat {
    pub path: String,
    pub status: &'static str,
    pub added: usize,
    pub removed: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitDetail {
    pub hash: String,
    pub short_hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub subject: String,
    pub body: String,
    pub refs: Vec<String>,
    pub files: Vec<CommitFileStat>,
    pub diff: String,
    pub truncated: bool,
}

fn valid_git_hash(hash: &str) -> bool {
    (4..=40).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn inspect_git_commit(root: &Path, hash: &str) -> Result<GitCommitDetail, String> {
    if !valid_git_hash(hash) {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    let root_s = root.to_string_lossy();
    let meta = run_cli(
        "git",
        &[
            "-C",
            &root_s,
            "show",
            "-s",
            "--format=%H\x1f%h\x1f%P\x1f%an\x1f%aI\x1f%s\x1f%D\x1f%b",
            hash,
        ],
        Some(root),
    );
    if !meta.ok || meta.stdout.trim().is_empty() {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    let parts: Vec<&str> = meta.stdout.splitn(8, '\x1f').collect();
    let full_hash = (*parts.first().unwrap_or(&hash)).to_owned();
    let short_raw = *parts.get(1).unwrap_or(&"");
    let num = run_cli(
        "git",
        &["-C", &root_s, "-c", "core.quotepath=false", "show", "-m", "--first-parent", "--numstat", "--format=", hash],
        Some(root),
    );
    let mut files = Vec::new();
    if num.ok {
        for line in num.stdout.lines() {
            let mut cols = line.splitn(3, '\t');
            let (Some(a), Some(r), Some(p)) = (cols.next(), cols.next(), cols.next()) else {
                continue;
            };
            files.push(CommitFileStat {
                path: p.to_owned(),
                status: "edit",
                added: a.parse().unwrap_or(0),
                removed: r.parse().unwrap_or(0),
            });
        }
    }
    let show = run_cli(
        "git",
        &["-C", &root_s, "-c", "core.quotepath=false", "show", "-m", "--first-parent", "--format=", "--unified=3", hash],
        Some(root),
    );
    let raw_diff = if show.ok { show.stdout } else { String::new() };
    let truncated = raw_diff.len() > MAX_DIFF_BYTES;
    let diff = if truncated {
        raw_diff.chars().take(MAX_DIFF_BYTES).collect()
    } else {
        raw_diff
    };

    Ok(GitCommitDetail {
        short_hash: if short_raw.is_empty() {
            full_hash.chars().take(7).collect()
        } else {
            short_raw.to_owned()
        },
        hash: full_hash,
        parents: parts
            .get(2)
            .unwrap_or(&"")
            .split_whitespace()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        author: (*parts.get(3).unwrap_or(&"")).to_owned(),
        date: (*parts.get(4).unwrap_or(&"")).to_owned(),
        subject: (*parts.get(5).unwrap_or(&"")).to_owned(),
        refs: parts
            .get(6)
            .unwrap_or(&"")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        body: parts.get(7).unwrap_or(&"").trim().to_owned(),
        files,
        diff,
        truncated,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileDiff {
    pub path: String,
    pub diff: String,
    pub truncated: bool,
}

pub fn inspect_git_file_diff(root: &Path, file_path: &str, staged: bool) -> Result<GitFileDiff, String> {
    inspect_git_file_diff_at(root, file_path, staged, None)
}

pub fn inspect_git_file_diff_at(
    root: &Path,
    file_path: &str,
    staged: bool,
    commit: Option<&str>,
) -> Result<GitFileDiff, String> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() || trimmed.contains("..") || Path::new(trimmed).is_absolute() || is_sensitive_path(trimmed) {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let root_s = root.to_string_lossy();
    if let Some(commit_hash) = commit.map(str::trim).filter(|s| !s.is_empty()) {
        if !valid_git_hash(commit_hash) {
            return Err("PROJECT_GIT_FAILED".to_owned());
        }
        let show = run_cli(
            "git",
            &[
                "-C",
                root_s.as_ref(),
                "-c",
                "core.quotepath=false",
                "show",
                "-m",
                "--first-parent",
                "--format=",
                "--unified=3",
                commit_hash,
                "--",
                trimmed,
            ],
            Some(root),
        );
        let raw_commit = if show.ok { show.stdout } else { String::new() };
        let truncated_commit = raw_commit.len() > MAX_DIFF_BYTES;
        let diff_commit = if truncated_commit {
            raw_commit.chars().take(MAX_DIFF_BYTES).collect()
        } else {
            raw_commit
        };
        return Ok(GitFileDiff {
            path: trimmed.to_owned(),
            diff: diff_commit,
            truncated: truncated_commit,
        });
    }
    let mut args = vec!["-C", root_s.as_ref(), "-c", "core.quotepath=false", "diff", "--unified=3"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.push(trimmed);
    let res = run_cli("git", &args, Some(root));
    let mut raw = if res.ok { res.stdout } else { String::new() };
    let mut untracked_truncated = false;
    if raw.trim().is_empty() && !staged {
        if let Ok(abs) = safe_resolve_inside(root, trimmed, false) {
            if let Ok(meta) = fs::metadata(&abs) {
                let file_len = meta.len() as usize;
                let read_cap = MAX_DIFF_BYTES;
                if let Ok(mut file) = File::open(&abs) {
                    let mut buf = Vec::with_capacity(file_len.min(read_cap));
                    if file.by_ref().take(read_cap as u64).read_to_end(&mut buf).is_ok() && !buf.contains(&0) {
                        let text = String::from_utf8_lossy(&buf);
                        let all_lines: Vec<&str> = text.lines().collect();
                        let max_lines = 2000usize;
                        untracked_truncated = file_len > read_cap || all_lines.len() > max_lines;
                        let shown: Vec<String> = all_lines.into_iter().take(max_lines).map(|l| format!("+{l}")).collect();
                        raw = format!(
                            "diff --git a/{trimmed} b/{trimmed}\nnew file mode 100644\n--- /dev/null\n+++ b/{trimmed}\n@@ -0,0 +1,{} @@\n{}",
                            shown.len(),
                            shown.join("\n")
                        );
                    }
                }
            }
        }
    }
    let truncated = untracked_truncated || raw.len() > MAX_DIFF_BYTES;
    let diff = if raw.len() > MAX_DIFF_BYTES {
        raw.chars().take(MAX_DIFF_BYTES).collect()
    } else {
        raw
    };
    Ok(GitFileDiff {
        path: trimmed.to_owned(),
        diff,
        truncated,
    })
}

pub fn git_fetch(root: &Path) -> Result<String, String> {
    let root_s = root.to_string_lossy();
    let res = run_cli("git", &["-C", &root_s, "fetch", "--all", "--prune"], Some(root));
    if !res.ok {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    let msg = if !res.stderr.trim().is_empty() {
        res.stderr.trim().to_owned()
    } else if !res.stdout.trim().is_empty() {
        res.stdout.trim().to_owned()
    } else {
        "已完成远程同步".to_owned()
    };
    Ok(msg)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCreateRequest {
    pub branch: String,
    pub base_branch: Option<String>,
    pub dir_name: Option<String>,
}

pub fn create_worktree(root: &Path, req: &WorktreeCreateRequest) -> Result<String, String> {
    let branch = req.branch.trim();
    if branch.is_empty() || branch.starts_with('-') {
        return Err("PROJECT_BRANCH_INVALID".to_owned());
    }
    let check = run_cli("git", &["check-ref-format", "--branch", branch], Some(root));
    if !check.ok {
        return Err("PROJECT_BRANCH_INVALID".to_owned());
    }
    let raw_slug = req
        .dir_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(branch);
    let slug: String = raw_slug
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(48)
        .collect();
    let slug = if slug.is_empty() { "worktree" } else { slug.as_str() };
    let abs_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let base_name = abs_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("repo");
    let parent = abs_root.parent().ok_or_else(|| "PROJECT_PATH_REJECTED".to_owned())?;
    let target = parent.join(format!("{base_name}-{slug}"));
    if target.exists() {
        return Err("PROJECT_PATH_REJECTED".to_owned());
    }
    let target_s = target.to_string_lossy().to_string();
    let root_s = root.to_string_lossy().to_string();
    let branch_ref = format!("refs/heads/{branch}");
    let exists = run_cli(
        "git",
        &["-C", &root_s, "show-ref", "--verify", "--quiet", &branch_ref],
        Some(root),
    );
    let base = req
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));
    let mut args = vec!["-C", root_s.as_str(), "worktree", "add"];
    if exists.ok {
        args.push(target_s.as_str());
        args.push(branch);
    } else {
        args.push("-b");
        args.push(branch);
        args.push(target_s.as_str());
        if let Some(b) = base {
            args.push(b);
        }
    }
    let res = run_cli("git", &args, Some(root));
    if !res.ok {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    Ok(target_s)
}

pub fn remove_worktree(
    root: &Path,
    wt_path: &Path,
    main_path: &Path,
    force: bool,
) -> Result<(), String> {
    if normalize_path(wt_path) == normalize_path(main_path) {
        return Err("PROJECT_WORKTREE_MAIN".to_owned());
    }
    let root_s = root.to_string_lossy().to_string();
    let wt_s = wt_path.to_string_lossy().to_string();
    let mut args = vec!["-C", root_s.as_str(), "worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(wt_s.as_str());
    let res = run_cli("git", &args, Some(root));
    if !res.ok {
        return Err("PROJECT_GIT_FAILED".to_owned());
    }
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GithubInspectOptions {
    pub branch: Option<String>,
    pub pr_state: Option<String>,
    pub issue_state: Option<String>,
}

fn extract_gh_login(output: &str) -> Option<String> {
    for line in output.lines() {
        if let Some(pos) = line.to_ascii_lowercase().find("account ") {
            let after = line[pos + "account ".len()..].trim();
            if let Some(login) = after.split_whitespace().next() {
                let clean = login.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
                if !clean.is_empty() {
                    return Some(clean.to_owned());
                }
            }
        }
    }
    None
}

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn inspect_project_github(root: &Path, opts: &GithubInspectOptions) -> Value {
    let remote_repo = first_remote_url(root).as_deref().and_then(parse_git_remote_repo);
    let auth = run_cli("gh", &["auth", "status"], Some(root));
    let combined = format!("{}\n{}", auth.stdout, auth.stderr);
    let login = auth.ok.then(|| extract_gh_login(&combined)).flatten();

    if !auth.ok || login.is_none() {
        return json!({
            "available": false,
            "authSource": "none",
            "login": null,
            "remoteRepo": remote_repo,
            "repoInfo": null,
            "myCommits": [],
            "pullRequests": [],
            "issues": [],
            "error": "未检测到可用的 GitHub CLI 登录态，请先执行 gh auth login 或在设置页连接账号。",
            "fetchedAt": now_iso(),
        });
    }
    let login = login.unwrap_or_default();
    let Some(ref repo) = remote_repo else {
        return json!({
            "available": false,
            "authSource": "gh-cli",
            "login": login,
            "remoteRepo": null,
            "repoInfo": null,
            "myCommits": [],
            "pullRequests": [],
            "issues": [],
            "error": "当前仓库未配置 GitHub 远程地址（origin）。",
            "fetchedAt": now_iso(),
        });
    };

    let pr_state = match opts.pr_state.as_deref() {
        Some("open") => "open",
        Some("closed") => "closed",
        _ => "all",
    };
    let issue_state = match opts.issue_state.as_deref() {
        Some("closed") => "closed",
        Some("all") => "all",
        _ => "open",
    };
    let branch_param = opts
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .map(|b| format!("&sha={}", pct_encode(b)))
        .unwrap_or_default();

    let repo_res = run_cli(
        "gh",
        &[
            "repo",
            "view",
            repo,
            "--json",
            "nameWithOwner,description,isPrivate,defaultBranchRef,url,stargazerCount,forkCount,issues,pushedAt",
        ],
        Some(root),
    );
    let pr_res = run_cli(
        "gh",
        &[
            "pr",
            "list",
            "--repo",
            repo,
            "--state",
            pr_state,
            "--limit",
            "30",
            "--json",
            "number,title,state,isDraft,author,headRefName,baseRefName,createdAt,updatedAt,url,additions,deletions,reviewDecision,statusCheckRollup,body",
        ],
        Some(root),
    );
    let issue_res = run_cli(
        "gh",
        &[
            "issue",
            "list",
            "--repo",
            repo,
            "--state",
            issue_state,
            "--limit",
            "30",
            "--json",
            "number,title,state,author,labels,comments,createdAt,updatedAt,url,body",
        ],
        Some(root),
    );
    let commits_endpoint = format!("repos/{repo}/commits?author={}&per_page=25{branch_param}", pct_encode(&login));
    let commit_res = run_cli("gh", &["api", &commits_endpoint], Some(root));

    let repo_info = if repo_res.ok {
        serde_json::from_str::<Value>(&repo_res.stdout).ok().map(|r| {
            json!({
                "fullName": r["nameWithOwner"].as_str().unwrap_or(repo),
                "description": r["description"],
                "isPrivate": r["isPrivate"].as_bool().unwrap_or(false),
                "defaultBranch": r["defaultBranchRef"]["name"].as_str().unwrap_or("main"),
                "url": r["url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}")),
                "stargazerCount": r["stargazerCount"].as_u64().unwrap_or(0),
                "forkCount": r["forkCount"].as_u64().unwrap_or(0),
                "openIssueCount": r["issues"]["totalCount"].as_u64().unwrap_or(0),
                "pushedAt": r["pushedAt"],
            })
        })
    } else {
        None
    };

    let mut pull_requests = Vec::new();
    if pr_res.ok {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&pr_res.stdout) {
            for pr in items {
                let rollup = pr["statusCheckRollup"].as_array().cloned().unwrap_or_default();
                let failed = rollup
                    .iter()
                    .filter(|c| {
                        matches!(
                            c["conclusion"].as_str(),
                            Some("FAILURE" | "ERROR")
                        ) || matches!(c["state"].as_str(), Some("FAILURE"))
                    })
                    .count();
                let pending = rollup
                    .iter()
                    .filter(|c| {
                        c["status"].as_str() == Some("IN_PROGRESS") || c["state"].as_str() == Some("PENDING")
                    })
                    .count();
                let checks_summary = if rollup.is_empty() {
                    Value::Null
                } else if failed > 0 {
                    Value::String(format!("{failed} 项检查失败"))
                } else if pending > 0 {
                    Value::String(format!("{pending} 项进行中"))
                } else {
                    Value::String(format!("{} 项检查通过", rollup.len()))
                };
                let num = pr["number"].as_u64().unwrap_or(0);
                pull_requests.push(json!({
                    "number": num,
                    "title": pr["title"].as_str().unwrap_or(""),
                    "state": pr["state"].as_str().unwrap_or("OPEN"),
                    "isDraft": pr["isDraft"].as_bool().unwrap_or(false),
                    "author": pr["author"]["login"].as_str().unwrap_or(""),
                    "headRef": pr["headRefName"].as_str().unwrap_or(""),
                    "baseRef": pr["baseRefName"].as_str().unwrap_or(""),
                    "createdAt": pr["createdAt"].as_str().unwrap_or(""),
                    "updatedAt": pr["updatedAt"].as_str().unwrap_or(""),
                    "url": pr["url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}/pull/{num}")),
                    "additions": pr["additions"].as_u64().unwrap_or(0),
                    "deletions": pr["deletions"].as_u64().unwrap_or(0),
                    "reviewDecision": pr["reviewDecision"],
                    "checksSummary": checks_summary,
                    "body": pr["body"].as_str().unwrap_or("").chars().take(16000).collect::<String>(),
                }));
            }
        }
    }

    let mut issues = Vec::new();
    if issue_res.ok {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&issue_res.stdout) {
            for issue in items {
                let num = issue["number"].as_u64().unwrap_or(0);
                let labels: Vec<String> = issue["labels"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|l| l["name"].as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                let comments_count = issue["comments"]
                    .as_array()
                    .map(Vec::len)
                    .or_else(|| issue["comments"]["totalCount"].as_u64().map(|n| n as usize))
                    .unwrap_or(0);
                issues.push(json!({
                    "number": num,
                    "title": issue["title"].as_str().unwrap_or(""),
                    "state": issue["state"].as_str().unwrap_or("OPEN"),
                    "author": issue["author"]["login"].as_str().unwrap_or(""),
                    "labels": labels,
                    "commentsCount": comments_count,
                    "createdAt": issue["createdAt"].as_str().unwrap_or(""),
                    "updatedAt": issue["updatedAt"].as_str().unwrap_or(""),
                    "url": issue["url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}/issues/{num}")),
                    "body": issue["body"].as_str().unwrap_or("").chars().take(16000).collect::<String>(),
                }));
            }
        }
    }

    let mut my_commits = Vec::new();
    if commit_res.ok {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&commit_res.stdout) {
            for item in items {
                let Some(sha) = item["sha"].as_str() else {
                    continue;
                };
                let msg = item["commit"]["message"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("");
                my_commits.push(json!({
                    "sha": sha,
                    "shortSha": sha.chars().take(7).collect::<String>(),
                    "message": msg,
                    "author": item["commit"]["author"]["name"].as_str().unwrap_or(&login),
                    "login": item["author"]["login"].as_str().unwrap_or(&login),
                    "date": item["commit"]["author"]["date"].as_str().unwrap_or(""),
                    "url": item["html_url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}/commit/{sha}")),
                }));
            }
        }
    }

    let error = if !repo_res.ok && !pr_res.ok && !issue_res.ok {
        Value::String("PROJECT_GITHUB_UNAVAILABLE".to_owned())
    } else {
        Value::Null
    };
    json!({
        "available": error.is_null(),
        "authSource": "gh-cli",
        "login": login,
        "remoteRepo": repo,
        "repoInfo": repo_info,
        "myCommits": my_commits,
        "pullRequests": pull_requests,
        "issues": issues,
        "error": error,
        "fetchedAt": now_iso(),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePrRequest {
    pub title: String,
    pub body: String,
    pub head: String,
    pub base: String,
    #[serde(default)]
    pub draft: bool,
}

pub fn create_github_pr(root: &Path, req: &CreatePrRequest) -> Result<(String, Option<u64>), String> {
    let title = req.title.trim();
    let head = req.head.trim();
    let base = req.base.trim();
    if title.is_empty()
        || head.is_empty()
        || base.is_empty()
        || head.starts_with('-')
        || base.starts_with('-')
    {
        return Err("PROJECT_PR_INVALID".to_owned());
    }
    let repo = first_remote_url(root)
        .as_deref()
        .and_then(parse_git_remote_repo)
        .ok_or_else(|| "PROJECT_GITHUB_UNAVAILABLE".to_owned())?;
    let mut args = vec![
        "pr",
        "create",
        "--repo",
        repo.as_str(),
        "--head",
        head,
        "--base",
        base,
        "--title",
        title,
        "--body",
        req.body.as_str(),
    ];
    if req.draft {
        args.push("--draft");
    }
    let res = run_cli("gh", &args, Some(root));
    if !res.ok {
        let msg = res.stderr.trim();
        return Err(if msg.is_empty() {
            "PROJECT_GITHUB_UNAVAILABLE".to_owned()
        } else {
            msg.chars().take(240).collect()
        });
    }
    let url = res
        .stdout
        .lines()
        .rfind(|l| !l.trim().is_empty())
        .map(str::trim)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("https://github.com/{repo}/pulls"));
    let number = url
        .rsplit_once("/pull/")
        .and_then(|(_, rest)| rest.split('/').next()?.parse::<u64>().ok());
    Ok((url, number))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git command should run");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn remote_and_url_validation() {
        assert_eq!(
            parse_git_remote_repo("https://github.com/ydan120980-source/helm.git").as_deref(),
            Some("ydan120980-source/helm")
        );
        assert_eq!(
            parse_git_remote_repo("git@github.com:pingdotgg/t3code.git").as_deref(),
            Some("pingdotgg/t3code")
        );
        assert_eq!(parse_git_remote_repo("https://gitlab.com/a/b.git"), None);
        assert!(is_safe_openable_url("https://github.com/a/b/pull/1").is_some());
        assert!(is_safe_openable_url("https://user:pass@github.com/a/b").is_none());
        assert!(is_safe_openable_url("https://evil.example/a/b").is_none());
    }

    #[test]
    fn overview_docs_git_and_worktree_conflicts_work() {
        let tmp = tempfile::tempdir().unwrap();
        let main_repo = tmp.path().join("demo");
        let wt_feature = tmp.path().join("demo-wt");
        let outside = tmp.path().join("outside.md");
        fs::write(&outside, "# secret").unwrap();
        fs::create_dir_all(main_repo.join("src")).unwrap();
        fs::create_dir_all(main_repo.join("docs")).unwrap();

        let status = Command::new("git")
            .args(["init", "-b", "main"])
            .arg(&main_repo)
            .status()
            .unwrap();
        assert!(status.success());
        git(&main_repo, &["config", "user.name", "Test User"]);
        git(&main_repo, &["config", "user.email", "test@example.com"]);
        git(&main_repo, &["remote", "add", "origin", "https://github.com/org/demo.git"]);

        fs::write(
            main_repo.join("package.json"),
            r#"{"name":"demo","description":"Demo","scripts":{"test":"node --test"},"dependencies":{"react":"^19.0.0"},"devDependencies":{"tailwindcss":"^4.0.0"}}"#,
        )
        .unwrap();
        fs::write(main_repo.join("README.md"), "# Demo\n\nHi").unwrap();
        fs::write(main_repo.join("docs/PLAN.md"), "# Plan").unwrap();
        fs::write(main_repo.join("src/index.ts"), "export const x = 1;\n").unwrap();
        fs::write(main_repo.join(".env"), "SECRET=1").unwrap();

        git(&main_repo, &["add", "package.json", "README.md", "docs/PLAN.md", "src/index.ts"]);
        git(&main_repo, &["commit", "-m", "init"]);

        let wt_s = wt_feature.to_string_lossy().to_string();
        git(&main_repo, &["worktree", "add", "-b", "codex/wt1", &wt_s, "main"]);

        // Overlapping edits in both worktrees on src/index.ts
        fs::write(main_repo.join("src/index.ts"), "export const x = 2;\n").unwrap();
        fs::write(wt_feature.join("src/index.ts"), "export const x = 3;\n").unwrap();

        let overview = inspect_project_overview(&main_repo, "p1").unwrap();
        assert_eq!(overview.name, "demo");
        assert!(overview.stack.iter().any(|s| s.name == "React"));
        assert!(overview.stack.iter().any(|s| s.name == "Tailwind CSS"));
        assert!(overview.plans.iter().any(|d| d.path == "docs/PLAN.md"));
        assert!(!overview.docs.iter().any(|d| d.name == ".env"));

        let doc = read_project_doc(&main_repo, "README.md").unwrap();
        assert!(doc.content.contains("Demo"));
        assert_eq!(
            read_project_doc(&main_repo, "../outside.md").err().as_deref(),
            Some("PROJECT_PATH_REJECTED")
        );
        assert_eq!(
            read_project_doc(&main_repo, ".env").err().as_deref(),
            Some("PROJECT_PATH_REJECTED")
        );

        let git_state = inspect_project_git(&main_repo, "p1", &GitInspectOptions::default());
        assert!(git_state.is_git);
        assert_eq!(git_state.worktrees.len(), 2);
        assert!(git_state
            .conflicts
            .iter()
            .any(|c| c.kind == "dirty-overlap" && c.files.contains(&"src/index.ts".to_owned())));
        assert!(!git_state.commits.is_empty());

        let detail = inspect_git_commit(&main_repo, &git_state.commits[0].hash).unwrap();
        assert_eq!(detail.subject, "init");

        let diff = inspect_git_file_diff(&main_repo, "src/index.ts", false).unwrap();
        assert!(diff.diff.contains("export const x = 2"));
        assert_eq!(
            inspect_git_file_diff(&main_repo, ".env", false).err().as_deref(),
            Some("PROJECT_PATH_REJECTED")
        );
    }
}
