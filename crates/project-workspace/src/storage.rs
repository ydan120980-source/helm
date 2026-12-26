use super::paths::{file_mtime_ms, is_sensitive_path, normalize_path, now_iso, run_git_safe};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_ARTIFACT_DEPTH: usize = 3;
const MAX_WALK_ENTRIES_PER_ARTIFACT: usize = 200_000;
const MAX_SCAN_MILLIS_PER_ARTIFACT: u64 = 4_000;
const MAX_CACHE_WALK_ENTRIES: usize = 80_000;
const MAX_CACHE_SCAN_MILLIS: u64 = 1_500;
const MAX_IN_USE_PROBES: usize = 48;
const STALE_IDLE_DAYS: u32 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtifactCategory {
    Build,
    Deps,
    Output,
    Cache,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageProjectInput {
    pub project_id: String,
    pub project_name: String,
    pub is_git: bool,
    pub worktrees: Vec<StorageWorktreeInput>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageWorktreeInput {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub is_main: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactEntry {
    pub id: String,
    pub project_id: String,
    pub worktree_id: String,
    pub rel_path: String,
    pub full_path: String,
    pub name: String,
    pub category: ArtifactCategory,
    pub ecosystem: &'static str,
    pub size_bytes: u64,
    pub file_count: u64,
    pub last_modified_ms: u64,
    pub idle_days: u32,
    pub in_use: bool,
    pub in_use_reason: Option<String>,
    pub truncated: bool,
    pub origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finding_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageWorktreeGroup {
    pub project_id: String,
    pub project_name: String,
    pub worktree_id: String,
    pub worktree_name: String,
    pub worktree_path: String,
    pub branch: Option<String>,
    pub is_main: bool,
    pub total_bytes: u64,
    pub reclaimable_bytes: u64,
    pub artifacts: Vec<ArtifactEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SharedCacheStatus {
    Active,
    Installed,
    NotFound,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedCacheInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: &'static str,
    pub status: SharedCacheStatus,
    pub path: Option<String>,
    pub size_bytes: Option<u64>,
    pub truncated: bool,
    pub hint: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageScanResult {
    pub scope: String,
    pub scanned_projects: usize,
    pub scanned_worktrees: usize,
    pub total_bytes: u64,
    pub reclaimable_bytes: u64,
    pub stale_build_bytes: u64,
    pub in_use_bytes: u64,
    pub groups: Vec<StorageWorktreeGroup>,
    pub shared_caches: Vec<SharedCacheInfo>,
    pub truncated: bool,
    pub scanned_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanItemStatus {
    Deleted,
    SkippedInUse,
    SkippedMissing,
    SkippedUnsafe,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanArtifactItemResult {
    pub project_id: String,
    pub worktree_id: String,
    pub rel_path: String,
    pub status: CleanItemStatus,
    pub freed_bytes: u64,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCleanResult {
    pub deleted_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub freed_bytes: u64,
    pub items: Vec<CleanArtifactItemResult>,
}

#[derive(Debug, Clone, Copy)]
struct ArtifactRuleMatch {
    category: ArtifactCategory,
    ecosystem: &'static str,
}

/// Strips Windows extended-length path prefixes (`\\?\` / `\\?\UNC\`) for clean UI display.
pub fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        stripped.to_owned()
    } else {
        raw.into_owned()
    }
}

#[cfg(windows)]
fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn artifact_id(project_id: &str, worktree_id: &str, rel_path: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(
        format!(
            "artifact:{project_id}:{worktree_id}:{}",
            rel_path.to_ascii_lowercase()
        )
        .as_bytes(),
    );
    let hex = format!("{:x}", hasher.finalize());
    hex[..16].to_owned()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn compute_idle_days(last_modified_ms: u64, current_ms: u64) -> u32 {
    if last_modified_ms == 0 || current_ms <= last_modified_ms {
        return 0;
    }
    let elapsed_ms = current_ms.saturating_sub(last_modified_ms);
    let days = elapsed_ms / 86_400_000;
    u32::try_from(days).unwrap_or(u32::MAX)
}

fn has_file_in_dir(dir: &Path, candidates: &[&str]) -> bool {
    candidates.iter().any(|name| dir.join(name).is_file())
}

fn dir_has_extension(dir: &Path, exts: &[&str]) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if exts.iter().any(|ext| lower.ends_with(ext)) {
            return true;
        }
    }
    false
}

/// Rust `target` must either carry Cargo marker files inside itself or sit directly
/// beside a `Cargo.toml` in its immediate parent directory (never walking up to root).
fn is_rust_target_dir(dir: &Path, parent: &Path) -> bool {
    dir.join("CACHEDIR.TAG").is_file()
        || dir.join(".rustc_info.json").is_file()
        || dir.join(".cargo-lock").is_file()
        || parent.join("Cargo.toml").is_file()
}

/// Checks only the immediate parent directory for a build manifest so generic names
/// like `src/build` or `docs/dist` are never misclassified just because the repo root
/// contains `package.json` or `Cargo.toml`.
fn has_build_manifest_in_dir(parent: &Path) -> bool {
    has_file_in_dir(
        parent,
        &[
            "package.json",
            "Cargo.toml",
            "pyproject.toml",
            "setup.py",
            "CMakeLists.txt",
            "Makefile",
            "tsconfig.json",
            "vite.config.ts",
            "vite.config.js",
            "vite.config.mjs",
            "next.config.js",
            "next.config.mjs",
            "next.config.ts",
            "electron-builder.yml",
            "electron-builder.json",
            "tauri.conf.json",
        ],
    )
}

fn classify_artifact_dir(dir: &Path, name: &str, parent: &Path) -> Option<ArtifactRuleMatch> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "target" => {
            if is_rust_target_dir(dir, parent) {
                Some(ArtifactRuleMatch {
                    category: ArtifactCategory::Build,
                    ecosystem: "Rust",
                })
            } else if parent.join("pom.xml").is_file() {
                Some(ArtifactRuleMatch {
                    category: ArtifactCategory::Build,
                    ecosystem: "Java",
                })
            } else {
                None
            }
        }
        "node_modules" => {
            if parent.join("package.json").is_file() {
                Some(ArtifactRuleMatch {
                    category: ArtifactCategory::Deps,
                    ecosystem: "Node.js",
                })
            } else {
                None
            }
        }
        ".venv" | "venv" => {
            if dir.join("pyvenv.cfg").is_file() {
                Some(ArtifactRuleMatch {
                    category: ArtifactCategory::Deps,
                    ecosystem: "Python",
                })
            } else {
                None
            }
        }
        ".pnpm-store" => Some(ArtifactRuleMatch {
            category: ArtifactCategory::Deps,
            ecosystem: "Node.js",
        }),
        ".next" | ".nuxt" | ".svelte-kit" | ".astro" | ".angular" | ".vite" | ".turbo"
        | ".parcel-cache" | ".webpack" | ".rsbuild" => Some(ArtifactRuleMatch {
            category: ArtifactCategory::Build,
            ecosystem: "Node.js",
        }),
        "cmake-build-debug" | "cmake-build-release" | "cmake-build-relwithdebinfo"
        | "cmake-build-minsizerel" => Some(ArtifactRuleMatch {
            category: ArtifactCategory::Build,
            ecosystem: "C/C++",
        }),
        "obj" | "bin" => {
            if dir_has_extension(parent, &[".csproj", ".fsproj", ".vbproj"]) {
                Some(ArtifactRuleMatch {
                    category: ArtifactCategory::Build,
                    ecosystem: ".NET",
                })
            } else {
                None
            }
        }
        "dist" | "out" | "build" => {
            if has_build_manifest_in_dir(parent) {
                let ecosystem = if has_file_in_dir(parent, &["package.json"]) {
                    "Node.js"
                } else if has_file_in_dir(parent, &["Cargo.toml"]) {
                    "Rust"
                } else if has_file_in_dir(parent, &["pyproject.toml", "setup.py"]) {
                    "Python"
                } else {
                    "通用"
                };
                Some(ArtifactRuleMatch {
                    category: ArtifactCategory::Output,
                    ecosystem,
                })
            } else {
                None
            }
        }
        "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" | ".tox" | ".nox"
        | "htmlcov" => Some(ArtifactRuleMatch {
            category: ArtifactCategory::Cache,
            ecosystem: "Python",
        }),
        "coverage" | ".nyc_output" | ".vitest" | ".sass-cache" => Some(ArtifactRuleMatch {
            category: ArtifactCategory::Cache,
            ecosystem: "Node.js",
        }),
        ".gradle" => Some(ArtifactRuleMatch {
            category: ArtifactCategory::Cache,
            ecosystem: "Java",
        }),
        ".cache" => {
            if has_build_manifest_in_dir(parent) {
                Some(ArtifactRuleMatch {
                    category: ArtifactCategory::Cache,
                    ecosystem: "通用",
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Checks whether a candidate directory contains any Git-tracked files.
/// Fail-closed: if `git` returns an error (e.g. dubious ownership or corrupted repo),
/// returns `true` so tracked sources are never accidentally deleted.
/// On Windows, uses case-insensitive literal pathspec `:(literal,icase)` so uppercase
/// variants like `BUILD` cannot bypass a tracked `build/` directory.
fn has_tracked_git_files(worktree_root: &Path, rel_path: &str) -> bool {
    let root_s = display_path(worktree_root);
    let clean = rel_path.replace('\\', "/");
    let clean = clean.trim_matches('/');
    if clean.is_empty() {
        return true;
    }
    let pathspec = if cfg!(windows) {
        format!(":(literal,icase){clean}")
    } else {
        format!(":(literal){clean}")
    };
    let out = run_git_safe(
        &["-C", &root_s, "ls-files", "--", &pathspec],
        Some(worktree_root),
    );
    if !out.ok {
        return true;
    }
    !out.stdout.trim().is_empty()
}

struct MeasureOutcome {
    size_bytes: u64,
    file_count: u64,
    last_modified_ms: u64,
    truncated: bool,
}

fn measure_dir_bounded(root: &Path, max_entries: usize, max_millis: u64) -> MeasureOutcome {
    let deadline = Instant::now() + Duration::from_millis(max_millis);
    let mut stack = vec![root.to_path_buf()];
    let mut size_bytes = 0u64;
    let mut file_count = 0u64;
    let mut visited = 0usize;
    let mut truncated = false;
    let mut last_modified_ms = fs::symlink_metadata(root)
        .map(|m| file_mtime_ms(&m))
        .unwrap_or(0);

    while let Some(dir) = stack.pop() {
        if visited >= max_entries || Instant::now() >= deadline {
            truncated = true;
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited >= max_entries || Instant::now() >= deadline {
                truncated = true;
                break;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let mtime = file_mtime_ms(&meta);
            if mtime > last_modified_ms {
                last_modified_ms = mtime;
            }
            if is_reparse_or_symlink(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                size_bytes = size_bytes.saturating_add(meta.len());
                file_count = file_count.saturating_add(1);
            }
        }
    }

    MeasureOutcome {
        size_bytes,
        file_count,
        last_modified_ms,
        truncated,
    }
}

#[cfg(windows)]
fn is_file_locked_by_other_process(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    match OpenOptions::new().read(true).share_mode(0).open(path) {
        Ok(_) => false,
        Err(err) => matches!(err.raw_os_error(), Some(32) | Some(33)),
    }
}

#[cfg(not(windows))]
fn is_file_locked_by_other_process(_path: &Path) -> bool {
    false
}

fn is_probe_candidate_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower == ".cargo-lock" || lower == "lock" || lower.ends_with(".lock") {
        return true;
    }
    matches!(
        Path::new(&lower).extension().and_then(|s| s.to_str()),
        Some("exe" | "dll" | "node" | "pyd" | "so" | "pdb")
    )
}

/// Non-destructive read-only BFS probe for files actively locked by running processes
/// (such as Cargo holding `.cargo-lock` or a running executable/native addon).
/// Uses true breadth-first traversal so shallow executables are probed before deep DLLs.
pub fn detect_artifact_in_use(dir: &Path) -> Option<String> {
    let cargo_lock = dir.join(".cargo-lock");
    if let Ok(meta) = fs::symlink_metadata(&cargo_lock) {
        if !is_reparse_or_symlink(&meta)
            && meta.is_file()
            && is_file_locked_by_other_process(&cargo_lock)
        {
            return Some("Cargo 构建进程正在占用 .cargo-lock".to_owned());
        }
    }

    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((dir.to_path_buf(), 0));
    let mut probed = 0usize;

    while let Some((cur, depth)) = queue.pop_front() {
        if probed >= MAX_IN_USE_PROBES {
            break;
        }
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        let mut children: Vec<fs::DirEntry> = entries.flatten().collect();
        children.sort_by_key(|e| e.file_name());
        for entry in children {
            if probed >= MAX_IN_USE_PROBES {
                break;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_reparse_or_symlink(&meta) {
                continue;
            }
            let fname = entry.file_name();
            let name = fname.to_string_lossy();
            if meta.is_file() {
                if is_probe_candidate_file(&name) {
                    probed += 1;
                    if is_file_locked_by_other_process(&path) {
                        return Some(format!("文件正被运行中的进程占用：{name}"));
                    }
                }
            } else if meta.is_dir() && depth < 2 {
                queue.push_back((path, depth + 1));
            }
        }
    }
    None
}

fn should_skip_traversal_dir(name: &str) -> bool {
    matches!(name, ".git" | ".hg" | ".svn")
}

fn scan_worktree_artifacts(
    project: &StorageProjectInput,
    wt: &StorageWorktreeInput,
    current_ms: u64,
) -> (StorageWorktreeGroup, bool) {
    let mut artifacts = Vec::new();
    let mut any_truncated = false;

    if let Ok(wt_real) = fs::canonicalize(&wt.path) {
        let mut stack: Vec<(PathBuf, String, usize)> = vec![(wt_real.clone(), String::new(), 0)];
        while let Some((dir, rel_prefix, depth)) = stack.pop() {
            if depth >= MAX_ARTIFACT_DEPTH {
                continue;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<fs::DirEntry> = entries.flatten().collect();
            children.sort_by_key(|e| e.file_name());

            for entry in children {
                // Fast check via DirEntry::file_type() avoids an extra stat syscall on every regular file.
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() || !ft.is_dir() {
                    continue;
                }
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    continue;
                }
                let fname = entry.file_name();
                let name = fname.to_string_lossy().to_string();
                if should_skip_traversal_dir(&name) {
                    continue;
                }
                let rel_path = if rel_prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{rel_prefix}/{name}")
                };
                if is_sensitive_path(&rel_path) {
                    continue;
                }

                if let Some(rule) = classify_artifact_dir(&path, &name, &dir) {
                    // Never surface directories that contain Git-tracked files.
                    if project.is_git && has_tracked_git_files(&wt_real, &rel_path) {
                        continue;
                    }
                    let measured = measure_dir_bounded(
                        &path,
                        MAX_WALK_ENTRIES_PER_ARTIFACT,
                        MAX_SCAN_MILLIS_PER_ARTIFACT,
                    );
                    if measured.truncated {
                        any_truncated = true;
                    }
                    let in_use_reason = detect_artifact_in_use(&path);
                    let in_use = in_use_reason.is_some();
                    let idle_days = compute_idle_days(measured.last_modified_ms, current_ms);
                    artifacts.push(ArtifactEntry {
                        id: artifact_id(&project.project_id, &wt.id, &rel_path),
                        project_id: project.project_id.clone(),
                        worktree_id: wt.id.clone(),
                        rel_path,
                        full_path: display_path(&path),
                        name,
                        category: rule.category,
                        ecosystem: rule.ecosystem,
                        size_bytes: measured.size_bytes,
                        file_count: measured.file_count,
                        last_modified_ms: measured.last_modified_ms,
                        idle_days,
                        in_use,
                        in_use_reason,
                        truncated: measured.truncated,
                        origin: "builtin".to_owned(),
                        source_agent: None,
                        reason: None,
                        finding_id: None,
                    });
                    // Do not descend into matched artifact directories to avoid double-counting.
                    continue;
                }

                if depth + 1 < MAX_ARTIFACT_DEPTH {
                    stack.push((path, rel_path, depth + 1));
                }
            }
        }
    }

    artifacts.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });

    let total_bytes: u64 = artifacts
        .iter()
        .fold(0u64, |acc, a| acc.saturating_add(a.size_bytes));
    let reclaimable_bytes: u64 = artifacts
        .iter()
        .filter(|a| !a.in_use)
        .fold(0u64, |acc, a| acc.saturating_add(a.size_bytes));

    let group = StorageWorktreeGroup {
        project_id: project.project_id.clone(),
        project_name: project.project_name.clone(),
        worktree_id: wt.id.clone(),
        worktree_name: wt.name.clone(),
        worktree_path: display_path(&wt.path),
        branch: wt.branch.clone(),
        is_main: wt.is_main,
        total_bytes,
        reclaimable_bytes,
        artifacts,
    };
    (group, any_truncated)
}

fn find_in_path(binary_names: &[&str]) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        for bin in binary_names {
            if dir.join(bin).is_file() {
                return true;
            }
        }
    }
    false
}

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

fn local_app_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

fn roaming_app_data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

fn first_existing_dir(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_dir()).cloned()
}

fn inspect_one_cache_dir(dir: &Path) -> (u64, bool) {
    let measured = measure_dir_bounded(dir, MAX_CACHE_WALK_ENTRIES, MAX_CACHE_SCAN_MILLIS);
    (measured.size_bytes, measured.truncated)
}

/// Read-only inspection of common local package and compiler shared caches.
/// Never reads credentials/config files and never mutates any directory.
pub fn inspect_shared_caches() -> Vec<SharedCacheInfo> {
    let home = user_home_dir();
    let local_app = local_app_data_dir();
    let roaming_app = roaming_app_data_dir();
    let mut out = Vec::with_capacity(5);

    // 1. Cargo registry/git package cache
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".cargo")));
    let cargo_cache_dirs: Vec<PathBuf> = cargo_home
        .as_ref()
        .map(|base| vec![base.join("registry"), base.join("git")])
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.is_dir())
        .collect();
    if !cargo_cache_dirs.is_empty() {
        let mut size = 0u64;
        let mut trunc = false;
        for d in &cargo_cache_dirs {
            let (s, t) = inspect_one_cache_dir(d);
            size = size.saturating_add(s);
            trunc |= t;
        }
        let shown_path = if cargo_cache_dirs.len() == 1 {
            Some(display_path(&cargo_cache_dirs[0]))
        } else {
            cargo_home.as_deref().map(display_path)
        };
        out.push(SharedCacheInfo {
            id: "cargo",
            label: "Cargo 全局包缓存",
            kind: "package",
            status: SharedCacheStatus::Active,
            path: shown_path,
            size_bytes: Some(size),
            truncated: trunc,
            hint: "本机多个 Rust 项目自动共用源码包缓存（只读展示）",
        });
    } else {
        out.push(SharedCacheInfo {
            id: "cargo",
            label: "Cargo 全局包缓存",
            kind: "package",
            status: SharedCacheStatus::NotFound,
            path: None,
            size_bytes: None,
            truncated: false,
            hint: "未检测到本机 Cargo 包缓存目录",
        });
    }

    // 2. sccache compiler shared cache
    let rustc_wrapper = std::env::var("RUSTC_WRAPPER").unwrap_or_default();
    let sccache_env_active = rustc_wrapper.to_ascii_lowercase().contains("sccache");
    let sccache_in_path = find_in_path(&["sccache.exe", "sccache"]);
    let mut sccache_candidates = Vec::new();
    if let Some(env_dir) = std::env::var_os("SCCACHE_DIR") {
        sccache_candidates.push(PathBuf::from(env_dir));
    }
    if let Some(la) = local_app.as_ref() {
        sccache_candidates.push(la.join("Mozilla").join("sccache").join("cache"));
    }
    if let Some(h) = home.as_ref() {
        sccache_candidates.push(h.join(".cache").join("sccache"));
    }
    let sccache_dir = first_existing_dir(&sccache_candidates);
    let (sccache_size, sccache_trunc) = match &sccache_dir {
        Some(dir) => {
            let (s, t) = inspect_one_cache_dir(dir);
            (Some(s), t)
        }
        None => (None, false),
    };
    let sccache_status = if sccache_env_active || sccache_dir.is_some() {
        SharedCacheStatus::Active
    } else if sccache_in_path {
        SharedCacheStatus::Installed
    } else {
        SharedCacheStatus::NotFound
    };
    out.push(SharedCacheInfo {
        id: "sccache",
        label: "sccache 编译共享缓存",
        kind: "compiler",
        status: sccache_status,
        path: sccache_dir.as_deref().map(display_path),
        size_bytes: sccache_size,
        truncated: sccache_trunc,
        hint: match sccache_status {
            SharedCacheStatus::Active => "已检测到编译共享缓存，多分支重复编译同一依赖时可复用",
            SharedCacheStatus::Installed => "已安装 sccache，尚未检测到启用环境变量或缓存目录",
            SharedCacheStatus::NotFound => "未检测到 sccache；多 Rust 副本并行编译时可考虑启用",
        },
    });

    // 3. pnpm content-addressable store
    let mut pnpm_candidates = Vec::new();
    if let Some(env_dir) = std::env::var_os("PNPM_STORE_DIR") {
        pnpm_candidates.push(PathBuf::from(env_dir));
    }
    if let Some(la) = local_app.as_ref() {
        pnpm_candidates.push(la.join("pnpm").join("store"));
    }
    if let Some(h) = home.as_ref() {
        pnpm_candidates.push(h.join(".pnpm-store"));
        pnpm_candidates.push(h.join(".local").join("share").join("pnpm").join("store"));
    }
    let pnpm_dir = first_existing_dir(&pnpm_candidates);
    let pnpm_in_path = find_in_path(&["pnpm.cmd", "pnpm.exe", "pnpm"]);
    let (pnpm_size, pnpm_trunc) = match &pnpm_dir {
        Some(dir) => {
            let (s, t) = inspect_one_cache_dir(dir);
            (Some(s), t)
        }
        None => (None, false),
    };
    let pnpm_status = if pnpm_dir.is_some() {
        SharedCacheStatus::Active
    } else if pnpm_in_path {
        SharedCacheStatus::Installed
    } else {
        SharedCacheStatus::NotFound
    };
    out.push(SharedCacheInfo {
        id: "pnpm",
        label: "pnpm 全局依赖仓库",
        kind: "package",
        status: pnpm_status,
        path: pnpm_dir.as_deref().map(display_path),
        size_bytes: pnpm_size,
        truncated: pnpm_trunc,
        hint: match pnpm_status {
            SharedCacheStatus::Active => "多个前端工作副本可通过文件链接共用相同依赖包",
            SharedCacheStatus::Installed => "已安装 pnpm，本机尚未生成全局依赖仓库",
            SharedCacheStatus::NotFound => "未检测到 pnpm 全局仓库",
        },
    });

    // 4. npm cache
    let mut npm_candidates = Vec::new();
    if let Some(la) = local_app.as_ref() {
        npm_candidates.push(la.join("npm-cache"));
    }
    if let Some(ra) = roaming_app.as_ref() {
        npm_candidates.push(ra.join("npm-cache"));
    }
    if let Some(h) = home.as_ref() {
        npm_candidates.push(h.join(".npm"));
    }
    let npm_dir = first_existing_dir(&npm_candidates);
    let npm_in_path = find_in_path(&["npm.cmd", "npm.exe", "npm"]);
    let (npm_size, npm_trunc) = match &npm_dir {
        Some(dir) => {
            let (s, t) = inspect_one_cache_dir(dir);
            (Some(s), t)
        }
        None => (None, false),
    };
    let npm_status = if npm_dir.is_some() {
        SharedCacheStatus::Active
    } else if npm_in_path {
        SharedCacheStatus::Installed
    } else {
        SharedCacheStatus::NotFound
    };
    out.push(SharedCacheInfo {
        id: "npm",
        label: "npm 下载缓存",
        kind: "package",
        status: npm_status,
        path: npm_dir.as_deref().map(display_path),
        size_bytes: npm_size,
        truncated: npm_trunc,
        hint: match npm_status {
            SharedCacheStatus::Active => "npm 下载压缩包本地缓存（仅只读展示，不自动清理）",
            SharedCacheStatus::Installed => "已安装 npm，本机尚未生成缓存目录",
            SharedCacheStatus::NotFound => "未检测到 npm 缓存目录",
        },
    });

    // 5. uv Python cache
    let mut uv_candidates = Vec::new();
    if let Some(env_dir) = std::env::var_os("UV_CACHE_DIR") {
        uv_candidates.push(PathBuf::from(env_dir));
    }
    if let Some(la) = local_app.as_ref() {
        uv_candidates.push(la.join("uv").join("cache"));
    }
    if let Some(h) = home.as_ref() {
        uv_candidates.push(h.join(".cache").join("uv"));
    }
    let uv_dir = first_existing_dir(&uv_candidates);
    let uv_in_path = find_in_path(&["uv.exe", "uv"]);
    let (uv_size, uv_trunc) = match &uv_dir {
        Some(dir) => {
            let (s, t) = inspect_one_cache_dir(dir);
            (Some(s), t)
        }
        None => (None, false),
    };
    let uv_status = if uv_dir.is_some() {
        SharedCacheStatus::Active
    } else if uv_in_path {
        SharedCacheStatus::Installed
    } else {
        SharedCacheStatus::NotFound
    };
    out.push(SharedCacheInfo {
        id: "uv",
        label: "uv Python 共享缓存",
        kind: "package",
        status: uv_status,
        path: uv_dir.as_deref().map(display_path),
        size_bytes: uv_size,
        truncated: uv_trunc,
        hint: match uv_status {
            SharedCacheStatus::Active => "多个 Python 环境可复用已下载和构建的包缓存",
            SharedCacheStatus::Installed => "已安装 uv，本机尚未生成缓存目录",
            SharedCacheStatus::NotFound => "未检测到 uv 缓存目录",
        },
    });

    out
}

pub fn inspect_projects_storage_with_caches(
    projects: &[StorageProjectInput],
    scope: &str,
    shared_caches: Vec<SharedCacheInfo>,
) -> StorageScanResult {
    let current_ms = now_ms();
    let mut groups = Vec::new();
    let mut seen_worktree_paths = HashSet::new();
    let mut any_truncated = false;

    let mut work_items: Vec<(&StorageProjectInput, &StorageWorktreeInput)> = Vec::new();
    for project in projects {
        for wt in &project.worktrees {
            if !wt.path.is_dir() {
                continue;
            }
            let norm = normalize_path(&wt.path);
            if !seen_worktree_paths.insert(norm) {
                continue;
            }
            work_items.push((project, wt));
        }
    }
    let scanned_worktrees = work_items.len();
    if work_items.len() >= 2 {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cursor = AtomicUsize::new(0);
        let slots: Vec<std::sync::Mutex<Option<(StorageWorktreeGroup, bool)>>> =
            (0..work_items.len()).map(|_| std::sync::Mutex::new(None)).collect();
        let workers = work_items.len().min(4);
        std::thread::scope(|s| {
            for _ in 0..workers {
                let cursor = &cursor;
                let slots = &slots;
                let work_items = &work_items;
                s.spawn(move || loop {
                    let pos = cursor.fetch_add(1, Ordering::Relaxed);
                    if pos >= work_items.len() {
                        break;
                    }
                    let (project, wt) = work_items[pos];
                    let res = scan_worktree_artifacts(project, wt, current_ms);
                    if let Ok(mut guard) = slots[pos].lock() {
                        *guard = Some(res);
                    }
                });
            }
        });
        for slot in slots {
            if let Some((group, truncated)) = slot.into_inner().ok().flatten() {
                any_truncated |= truncated;
                groups.push(group);
            }
        }
    } else {
        for (project, wt) in work_items {
            let (group, truncated) = scan_worktree_artifacts(project, wt, current_ms);
            any_truncated |= truncated;
            groups.push(group);
        }
    }

    groups.sort_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| a.project_name.cmp(&b.project_name))
            .then_with(|| b.is_main.cmp(&a.is_main))
            .then_with(|| a.worktree_name.cmp(&b.worktree_name))
    });

    let total_bytes: u64 = groups
        .iter()
        .fold(0u64, |acc, g| acc.saturating_add(g.total_bytes));
    let reclaimable_bytes: u64 = groups
        .iter()
        .fold(0u64, |acc, g| acc.saturating_add(g.reclaimable_bytes));
    let stale_build_bytes: u64 = groups
        .iter()
        .flat_map(|g| g.artifacts.iter())
        .filter(|a| {
            !a.in_use
                && a.idle_days >= STALE_IDLE_DAYS
                && a.category != ArtifactCategory::Deps
        })
        .fold(0u64, |acc, a| acc.saturating_add(a.size_bytes));
    let in_use_bytes: u64 = groups
        .iter()
        .flat_map(|g| g.artifacts.iter())
        .filter(|a| a.in_use)
        .fold(0u64, |acc, a| acc.saturating_add(a.size_bytes));

    StorageScanResult {
        scope: scope.to_owned(),
        scanned_projects: projects.len(),
        scanned_worktrees,
        total_bytes,
        reclaimable_bytes,
        stale_build_bytes,
        in_use_bytes,
        groups,
        shared_caches,
        truncated: any_truncated,
        scanned_at: now_iso(),
    }
}

pub fn inspect_projects_storage(
    projects: &[StorageProjectInput],
    scope: &str,
) -> StorageScanResult {
    inspect_projects_storage_with_caches(projects, scope, inspect_shared_caches())
}

/// Validates that `rel_path` resolves strictly inside `worktree_root`, traverses zero
/// symlinks/reparse points, matches a whitelisted artifact directory, and has zero Git-tracked files.
pub(crate) fn is_forbidden_custom_artifact_root(seg: &str) -> bool {
    matches!(
        seg.to_ascii_lowercase().as_str(),
        "src"
            | "crates"
            | "src-tauri"
            | "ui"
            | "client"
            | "frontend"
            | "backend"
            | "server"
            | "web"
            | "lib"
            | "app"
            | "packages"
            | "tests"
            | "test"
            | "docs"
            | "scripts"
            | "assets"
            | "design"
            | "public"
            | "config"
            | "migrations"
            | "cmd"
            | "internal"
            | "pkg"
            | "core"
            | ".git"
            | ".github"
            | ".agents"
            | ".claude"
            | ".codex"
            | ".vscode"
    )
}

pub(crate) fn reject_absolute_or_leading_sep(raw: &str) -> bool {
    raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.starts_with("\\\\")
        || Path::new(raw).is_absolute()
        || (raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':')
}

fn validate_clean_target(
    worktree_root: &Path,
    rel_path: &str,
    is_git: bool,
) -> Result<PathBuf, (CleanItemStatus, String)> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err((CleanItemStatus::SkippedUnsafe, "路径为空或包含非法字符".to_owned()));
    }
    if reject_absolute_or_leading_sep(trimmed) {
        return Err((CleanItemStatus::SkippedUnsafe, "仅允许项目内部相对路径".to_owned()));
    }
    let clean = trimmed.replace('\\', "/");
    let clean = clean.trim_end_matches('/');
    if clean.is_empty() || is_sensitive_path(clean) {
        return Err((CleanItemStatus::SkippedUnsafe, "路径受保护，禁止清理".to_owned()));
    }

    let mut segments = Vec::new();
    for comp in Path::new(clean).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy().to_string();
                if should_skip_traversal_dir(&s) {
                    return Err((CleanItemStatus::SkippedUnsafe, "版本控制目录禁止清理".to_owned()));
                }
                segments.push(s);
            }
            _ => {
                return Err((CleanItemStatus::SkippedUnsafe, "仅允许项目内部相对路径".to_owned()));
            }
        }
    }
    if segments.is_empty() || segments.len() > MAX_ARTIFACT_DEPTH {
        return Err((CleanItemStatus::SkippedUnsafe, "目录层级超出允许范围".to_owned()));
    }

    let root_real = fs::canonicalize(worktree_root)
        .map_err(|_| (CleanItemStatus::SkippedMissing, "项目或工作副本目录不存在".to_owned()))?;

    let mut cur = root_real.clone();
    for seg in &segments {
        cur = cur.join(seg);
        let meta = match fs::symlink_metadata(&cur) {
            Ok(m) => m,
            Err(_) => {
                return Err((CleanItemStatus::SkippedMissing, "目录已不存在".to_owned()));
            }
        };
        if is_reparse_or_symlink(&meta) {
            return Err((
                CleanItemStatus::SkippedUnsafe,
                "检测到链接或映射目录，已自动跳过".to_owned(),
            ));
        }
        if !meta.is_dir() {
            return Err((CleanItemStatus::SkippedUnsafe, "目标不是目录".to_owned()));
        }
    }

    let target_real = fs::canonicalize(&cur)
        .map_err(|_| (CleanItemStatus::SkippedMissing, "无法解析目标目录".to_owned()))?;
    if target_real == root_real || !target_real.starts_with(&root_real) {
        return Err((CleanItemStatus::SkippedUnsafe, "目标超出项目目录边界".to_owned()));
    }

    let Some(parent) = target_real.parent() else {
        return Err((CleanItemStatus::SkippedUnsafe, "无效的父目录".to_owned()));
    };
    let name = target_real
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if classify_artifact_dir(&target_real, name, parent).is_none() {
        return Err((
            CleanItemStatus::SkippedUnsafe,
            "目标不在可清理构建产物白名单中".to_owned(),
        ));
    }

    if is_git {
        let canonical_rel = target_real
            .strip_prefix(&root_real)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| clean.to_owned());
        if has_tracked_git_files(&root_real, &canonical_rel) {
            return Err((
                CleanItemStatus::SkippedUnsafe,
                "目录内包含已纳入版本控制的文件或无法确认 Git 状态，已拒绝清理".to_owned(),
            ));
        }
    }

    Ok(target_real)
}

#[cfg(windows)]
fn clear_readonly_flag(path: &Path, meta: &fs::Metadata) {
    let mut perms = meta.permissions();
    if perms.readonly() {
        perms.set_readonly(false);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(windows))]
fn clear_readonly_flag(_path: &Path, _meta: &fs::Metadata) {}

/// Iteratively deletes a directory tree without ever following symlinks or Windows junctions.
/// Re-verifies `root` via `symlink_metadata` at entry to close TOCTOU symlink replacement.
/// Returns `(freed_bytes, first_error_if_any)`.
fn remove_dir_tree_no_follow(root: &Path) -> (u64, Option<String>) {
    let root_meta = match fs::symlink_metadata(root) {
        Ok(m) => m,
        Err(err) => return (0, Some(err.to_string())),
    };
    if is_reparse_or_symlink(&root_meta) {
        return (0, Some("目标目录在清理前变更为链接或映射目录，已中止".to_owned()));
    }
    if !root_meta.is_dir() {
        return (0, Some("目标路径不是目录".to_owned()));
    }

    let mut freed = 0u64;
    let mut first_err: Option<String> = None;
    let mut stack: Vec<(PathBuf, bool)> = vec![(root.to_path_buf(), false)];

    while let Some((dir, visited)) = stack.pop() {
        if visited {
            if let Ok(meta) = fs::symlink_metadata(&dir) {
                clear_readonly_flag(&dir, &meta);
            }
            if let Err(err) = fs::remove_dir(&dir) {
                if first_err.is_none() {
                    first_err = Some(err.to_string());
                }
            }
            continue;
        }

        let dir_meta = match fs::symlink_metadata(&dir) {
            Ok(m) => m,
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err.to_string());
                }
                continue;
            }
        };
        if is_reparse_or_symlink(&dir_meta) {
            continue;
        }

        stack.push((dir.clone(), true));
        let entries = match fs::read_dir(&dir) {
            Ok(it) => it,
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err.to_string());
                }
                continue;
            }
        };

        for entry in entries.flatten() {
            let path = entry.path();
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err.to_string());
                    }
                    continue;
                }
            };

            if is_reparse_or_symlink(&meta) {
                // Remove only the link/junction itself; never recurse into its destination.
                let res = if meta.is_dir() {
                    fs::remove_dir(&path).or_else(|_| fs::remove_file(&path))
                } else {
                    fs::remove_file(&path).or_else(|_| fs::remove_dir(&path))
                };
                if let Err(err) = res {
                    if first_err.is_none() {
                        first_err = Some(err.to_string());
                    }
                }
                continue;
            }

            if meta.is_dir() {
                stack.push((path, false));
            } else {
                let len = meta.len();
                clear_readonly_flag(&path, &meta);
                match fs::remove_file(&path) {
                    Ok(()) => freed = freed.saturating_add(len),
                    Err(err) => {
                        if first_err.is_none() {
                            first_err = Some(err.to_string());
                        }
                    }
                }
            }
        }
    }

    (freed, first_err)
}

pub(crate) fn measure_custom_dir_for_extension(
    worktree_root: &Path,
    rel_path: &str,
    is_git: bool,
) -> Option<(PathBuf, u64, u64, u64, u32, bool, Option<String>, bool)> {
    let target = validate_custom_worktree_dir(worktree_root, rel_path, is_git).ok()?;
    let current_ms = now_ms();
    let measured = measure_dir_bounded(
        &target,
        MAX_WALK_ENTRIES_PER_ARTIFACT,
        MAX_SCAN_MILLIS_PER_ARTIFACT,
    );
    let in_use_reason = detect_artifact_in_use(&target);
    let in_use = in_use_reason.is_some();
    let idle_days = compute_idle_days(measured.last_modified_ms, current_ms);
    Some((
        target,
        measured.size_bytes,
        measured.file_count,
        measured.last_modified_ms,
        idle_days,
        in_use,
        in_use_reason,
        measured.truncated,
    ))
}

pub(crate) fn artifact_id_for_extension(project_id: &str, worktree_id: &str, rel_path: &str) -> String {
    artifact_id(project_id, worktree_id, rel_path)
}

pub(crate) fn recompute_storage_totals(result: &mut StorageScanResult) {
    for g in &mut result.groups {
        g.artifacts.sort_by(|a, b| {
            b.size_bytes
                .cmp(&a.size_bytes)
                .then_with(|| a.rel_path.cmp(&b.rel_path))
        });
        g.total_bytes = g.artifacts.iter().fold(0u64, |acc, a| acc.saturating_add(a.size_bytes));
        g.reclaimable_bytes = g
            .artifacts
            .iter()
            .filter(|a| !a.in_use)
            .fold(0u64, |acc, a| acc.saturating_add(a.size_bytes));
    }
    result.groups.sort_by(|a, b| {
        b.total_bytes
            .cmp(&a.total_bytes)
            .then_with(|| a.project_name.cmp(&b.project_name))
            .then_with(|| b.is_main.cmp(&a.is_main))
            .then_with(|| a.worktree_name.cmp(&b.worktree_name))
    });
    result.total_bytes = result
        .groups
        .iter()
        .fold(0u64, |acc, g| acc.saturating_add(g.total_bytes));
    result.reclaimable_bytes = result
        .groups
        .iter()
        .fold(0u64, |acc, g| acc.saturating_add(g.reclaimable_bytes));
    result.stale_build_bytes = result
        .groups
        .iter()
        .flat_map(|g| g.artifacts.iter())
        .filter(|a| !a.in_use && a.idle_days >= STALE_IDLE_DAYS && a.category != ArtifactCategory::Deps)
        .fold(0u64, |acc, a| acc.saturating_add(a.size_bytes));
    result.in_use_bytes = result
        .groups
        .iter()
        .flat_map(|g| g.artifacts.iter())
        .filter(|a| a.in_use)
        .fold(0u64, |acc, a| acc.saturating_add(a.size_bytes));
}

pub(crate) fn validate_custom_worktree_dir(
    worktree_root: &Path,
    rel_path: &str,
    is_git: bool,
) -> Result<PathBuf, (CleanItemStatus, String)> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err((CleanItemStatus::SkippedUnsafe, "路径为空或包含非法字符".to_owned()));
    }
    if reject_absolute_or_leading_sep(trimmed) {
        return Err((CleanItemStatus::SkippedUnsafe, "仅允许项目内部相对路径".to_owned()));
    }
    let clean = trimmed.replace('\\', "/");
    let clean = clean.trim_end_matches('/');
    if clean.is_empty() || is_sensitive_path(clean) {
        return Err((CleanItemStatus::SkippedUnsafe, "路径受保护，禁止操作".to_owned()));
    }
    let first_seg = clean.split('/').next().unwrap_or("");
    if is_forbidden_custom_artifact_root(first_seg) {
        return Err((
            CleanItemStatus::SkippedUnsafe,
            "核心源码或配置顶层目录禁止作为产物规则清理".to_owned(),
        ));
    }

    let mut segments = Vec::new();
    for comp in Path::new(clean).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy().to_string();
                if should_skip_traversal_dir(&s) {
                    return Err((CleanItemStatus::SkippedUnsafe, "版本控制目录禁止清理".to_owned()));
                }
                segments.push(s);
            }
            _ => {
                return Err((CleanItemStatus::SkippedUnsafe, "仅允许项目内部相对路径".to_owned()));
            }
        }
    }
    if segments.is_empty() || segments.len() > 5 {
        return Err((CleanItemStatus::SkippedUnsafe, "目录层级超出允许范围".to_owned()));
    }

    let root_real = fs::canonicalize(worktree_root)
        .map_err(|_| (CleanItemStatus::SkippedMissing, "项目或工作副本目录不存在".to_owned()))?;

    let mut cur = root_real.clone();
    for seg in &segments {
        cur = cur.join(seg);
        let meta = match fs::symlink_metadata(&cur) {
            Ok(m) => m,
            Err(_) => return Err((CleanItemStatus::SkippedMissing, "目录已不存在".to_owned())),
        };
        if is_reparse_or_symlink(&meta) {
            return Err((CleanItemStatus::SkippedUnsafe, "检测到链接或映射目录，已自动跳过".to_owned()));
        }
        if !meta.is_dir() {
            return Err((CleanItemStatus::SkippedUnsafe, "目标不是目录".to_owned()));
        }
    }

    let target_real = fs::canonicalize(&cur)
        .map_err(|_| (CleanItemStatus::SkippedMissing, "无法解析目标目录".to_owned()))?;
    if target_real == root_real || !target_real.starts_with(&root_real) {
        return Err((CleanItemStatus::SkippedUnsafe, "目标超出项目目录边界".to_owned()));
    }

    if is_git {
        let canonical_rel = target_real
            .strip_prefix(&root_real)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| clean.to_owned());
        if has_tracked_git_files(&root_real, &canonical_rel) {
            return Err((
                CleanItemStatus::SkippedUnsafe,
                "目录内包含已纳入版本控制的文件，已拒绝清理".to_owned(),
            ));
        }
    }

    Ok(target_real)
}

pub(crate) fn clean_validated_custom_dir(
    project_id: &str,
    worktree_id: &str,
    worktree_root: &Path,
    rel_path: &str,
    is_git: bool,
) -> CleanArtifactItemResult {
    let target = match validate_custom_worktree_dir(worktree_root, rel_path, is_git) {
        Ok(p) => p,
        Err((status, msg)) => {
            return CleanArtifactItemResult {
                project_id: project_id.to_owned(),
                worktree_id: worktree_id.to_owned(),
                rel_path: rel_path.to_owned(),
                status,
                freed_bytes: 0,
                message: Some(msg),
            };
        }
    };
    if let Some(reason) = detect_artifact_in_use(&target) {
        return CleanArtifactItemResult {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            rel_path: rel_path.to_owned(),
            status: CleanItemStatus::SkippedInUse,
            freed_bytes: 0,
            message: Some(reason),
        };
    }
    let (freed_bytes, err) = remove_dir_tree_no_follow(&target);
    if !target.exists() {
        CleanArtifactItemResult {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            rel_path: rel_path.to_owned(),
            status: CleanItemStatus::Deleted,
            freed_bytes,
            message: None,
        }
    } else {
        CleanArtifactItemResult {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            rel_path: rel_path.to_owned(),
            status: CleanItemStatus::Failed,
            freed_bytes,
            message: Some(
                err.unwrap_or_else(|| "部分文件可能正被系统或外部进程占用，未能完全移除".to_owned()),
            ),
        }
    }
}

pub fn clean_artifact_target(
    project_id: &str,
    worktree_id: &str,
    worktree_root: &Path,
    rel_path: &str,
    is_git: bool,
) -> CleanArtifactItemResult {
    let target = match validate_clean_target(worktree_root, rel_path, is_git) {
        Ok(p) => p,
        Err((status, msg)) => {
            return CleanArtifactItemResult {
                project_id: project_id.to_owned(),
                worktree_id: worktree_id.to_owned(),
                rel_path: rel_path.to_owned(),
                status,
                freed_bytes: 0,
                message: Some(msg),
            };
        }
    };

    if let Some(reason) = detect_artifact_in_use(&target) {
        return CleanArtifactItemResult {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            rel_path: rel_path.to_owned(),
            status: CleanItemStatus::SkippedInUse,
            freed_bytes: 0,
            message: Some(reason),
        };
    }

    let (freed_bytes, err) = remove_dir_tree_no_follow(&target);
    if !target.exists() {
        CleanArtifactItemResult {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            rel_path: rel_path.to_owned(),
            status: CleanItemStatus::Deleted,
            freed_bytes,
            message: None,
        }
    } else {
        CleanArtifactItemResult {
            project_id: project_id.to_owned(),
            worktree_id: worktree_id.to_owned(),
            rel_path: rel_path.to_owned(),
            status: CleanItemStatus::Failed,
            freed_bytes,
            message: Some(
                err.unwrap_or_else(|| "部分文件可能正被系统或外部进程占用，未能完全移除".to_owned()),
            ),
        }
    }
}

pub fn summarize_clean_results(items: Vec<CleanArtifactItemResult>) -> StorageCleanResult {
    let mut deleted_count = 0usize;
    let mut skipped_count = 0usize;
    let mut failed_count = 0usize;
    let mut freed_bytes = 0u64;

    for item in &items {
        freed_bytes = freed_bytes.saturating_add(item.freed_bytes);
        match item.status {
            CleanItemStatus::Deleted => deleted_count += 1,
            CleanItemStatus::SkippedInUse
            | CleanItemStatus::SkippedMissing
            | CleanItemStatus::SkippedUnsafe => skipped_count += 1,
            CleanItemStatus::Failed => failed_count += 1,
        }
    }

    StorageCleanResult {
        deleted_count,
        skipped_count,
        failed_count,
        freed_bytes,
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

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
    fn scans_whitelisted_artifacts_and_skips_tracked_or_unrecognized_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("demo-rust-web");
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(repo.join("target/debug")).unwrap();
        fs::create_dir_all(repo.join("ui/node_modules/pkg/dist")).unwrap();
        fs::create_dir_all(repo.join("build")).unwrap();
        fs::create_dir_all(repo.join("dist")).unwrap();
        fs::create_dir_all(repo.join(".venv")).unwrap();
        fs::create_dir_all(repo.join("notes")).unwrap();

        fs::write(repo.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        fs::write(repo.join("ui/package.json"), r#"{"name":"ui"}"#).unwrap();
        fs::write(repo.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(repo.join("target/debug/app.bin"), vec![1u8; 4096]).unwrap();
        fs::write(repo.join("ui/node_modules/pkg/dist/index.js"), vec![2u8; 2048]).unwrap();
        fs::write(repo.join("build/script.sh"), "#!/bin/sh\necho hi\n").unwrap();
        fs::write(repo.join("dist/bundle.js"), vec![3u8; 1024]).unwrap();
        fs::write(repo.join(".venv/pyvenv.cfg"), "home = C:\\Python\n").unwrap();
        fs::write(repo.join(".venv/lib.bin"), vec![4u8; 512]).unwrap();
        fs::write(repo.join("notes/readme.txt"), "keep me").unwrap();

        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.name", "Tester"]);
        git(&repo, &["config", "user.email", "tester@example.com"]);
        git(&repo, &["add", "Cargo.toml", "src/main.rs", "build/script.sh"]);
        git(&repo, &["commit", "-m", "init"]);

        let input = StorageProjectInput {
            project_id: "p1".to_owned(),
            project_name: "demo-rust-web".to_owned(),
            is_git: true,
            worktrees: vec![StorageWorktreeInput {
                id: "wt1".to_owned(),
                name: "demo-rust-web".to_owned(),
                path: repo.clone(),
                branch: Some("main".to_owned()),
                is_main: true,
            }],
        };

        let result = inspect_projects_storage_with_caches(&[input], "project", Vec::new());
        assert_eq!(result.scanned_projects, 1);
        assert_eq!(result.scanned_worktrees, 1);
        assert_eq!(result.groups.len(), 1);

        let rels: Vec<&str> = result.groups[0]
            .artifacts
            .iter()
            .map(|a| a.rel_path.as_str())
            .collect();
        assert!(rels.contains(&"target"), "expected Rust target, got {rels:?}");
        assert!(rels.contains(&"ui/node_modules"), "expected ui/node_modules, got {rels:?}");
        assert!(rels.contains(&"dist"), "expected untracked dist, got {rels:?}");
        assert!(rels.contains(&".venv"), "expected .venv, got {rels:?}");
        assert!(!rels.contains(&"build"), "tracked build/ must never be listed");
        assert!(!rels.contains(&"src"), "source dir must never be listed");
        assert!(!rels.contains(&"notes"), "user dir must never be listed");
        assert!(!rels.iter().any(|r| r.contains("pkg/dist")));
        assert!(result.total_bytes >= 4096 + 2048 + 1024 + 512);
        for art in &result.groups[0].artifacts {
            assert!(
                !art.full_path.starts_with(r"\\?\"),
                "full_path must strip Windows extended prefix, got {}",
                art.full_path
            );
        }
    }

    #[test]
    fn non_git_nested_source_subdirs_are_never_misclassified_from_root_manifests() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("non-git-project");
        fs::create_dir_all(repo.join("src/target")).unwrap();
        fs::create_dir_all(repo.join("src/build")).unwrap();
        fs::create_dir_all(repo.join("docs/dist")).unwrap();
        fs::create_dir_all(repo.join("assets/out")).unwrap();
        fs::create_dir_all(repo.join("target/debug")).unwrap();

        fs::write(repo.join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        fs::write(repo.join("package.json"), r#"{"name":"demo"}"#).unwrap();
        fs::write(repo.join("src/target/mod.rs"), "pub fn keep() {}\n").unwrap();
        fs::write(repo.join("src/build/helper.ts"), "export const x = 1;\n").unwrap();
        fs::write(repo.join("docs/dist/guide.md"), "# Keep\n").unwrap();
        fs::write(repo.join("assets/out/logo.svg"), "<svg/>").unwrap();
        fs::write(repo.join("target/debug/bin.dat"), vec![7u8; 2048]).unwrap();

        let input = StorageProjectInput {
            project_id: "p-nongit".to_owned(),
            project_name: "non-git-project".to_owned(),
            is_git: false,
            worktrees: vec![StorageWorktreeInput {
                id: "wt-nongit".to_owned(),
                name: "non-git-project".to_owned(),
                path: repo.clone(),
                branch: None,
                is_main: true,
            }],
        };

        let scanned = inspect_projects_storage_with_caches(&[input], "project", Vec::new());
        let rels: Vec<&str> = scanned.groups[0]
            .artifacts
            .iter()
            .map(|a| a.rel_path.as_str())
            .collect();
        assert_eq!(rels, vec!["target"], "only root target beside Cargo.toml may match");

        for protected in ["src/target", "src/build", "docs/dist", "assets/out"] {
            let res = clean_artifact_target("p-nongit", "wt-nongit", &repo, protected, false);
            assert_eq!(
                res.status,
                CleanItemStatus::SkippedUnsafe,
                "nested source subdir {protected} must be rejected"
            );
        }
        assert!(repo.join("src/target/mod.rs").is_file());
        assert!(repo.join("src/build/helper.ts").is_file());
        assert!(repo.join("docs/dist/guide.md").is_file());
        assert!(repo.join("assets/out/logo.svg").is_file());
    }

    #[test]
    fn clean_rejects_escape_tracked_case_bypass_git_error_and_deletes_valid_artifact() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("clean-demo");
        let outside = tmp.path().join("outside-target");
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(repo.join("target/debug")).unwrap();
        fs::create_dir_all(repo.join("build")).unwrap();
        fs::create_dir_all(&outside).unwrap();

        fs::write(repo.join("Cargo.toml"), "[package]\nname=\"clean-demo\"\n").unwrap();
        fs::write(repo.join("src/lib.rs"), "pub fn f() {}\n").unwrap();
        fs::write(repo.join("target/debug/out.bin"), vec![9u8; 3000]).unwrap();
        fs::write(repo.join("build/keep.txt"), "tracked").unwrap();
        fs::write(outside.join("important.txt"), "do not delete").unwrap();

        git(&repo, &["init", "-b", "main"]);
        git(&repo, &["config", "user.name", "Tester"]);
        git(&repo, &["config", "user.email", "tester@example.com"]);
        git(&repo, &["add", "Cargo.toml", "src/lib.rs", "build/keep.txt"]);
        git(&repo, &["commit", "-m", "init"]);

        // Traversal escape rejected
        let r_escape = clean_artifact_target("p1", "wt1", &repo, "../outside-target", true);
        assert_eq!(r_escape.status, CleanItemStatus::SkippedUnsafe);
        assert!(outside.join("important.txt").is_file());

        // Non-whitelisted source dir rejected
        let r_src = clean_artifact_target("p1", "wt1", &repo, "src", true);
        assert_eq!(r_src.status, CleanItemStatus::SkippedUnsafe);
        assert!(repo.join("src/lib.rs").is_file());

        // Git-tracked `build/` rejected (exact case AND uppercase bypass attempt on Windows)
        let r_tracked = clean_artifact_target("p1", "wt1", &repo, "build", true);
        assert_eq!(r_tracked.status, CleanItemStatus::SkippedUnsafe);
        #[cfg(windows)]
        {
            let r_upper = clean_artifact_target("p1", "wt1", &repo, "BUILD", true);
            assert_eq!(r_upper.status, CleanItemStatus::SkippedUnsafe);
        }
        assert!(repo.join("build/keep.txt").is_file());

        // Valid whitelisted `target/` deleted and exact bytes freed
        let r_ok = clean_artifact_target("p1", "wt1", &repo, "target", true);
        assert_eq!(r_ok.status, CleanItemStatus::Deleted);
        assert_eq!(r_ok.freed_bytes, 3000);
        assert!(!repo.join("target").exists());

        // Second attempt reports missing cleanly
        let r_missing = clean_artifact_target("p1", "wt1", &repo, "target", true);
        assert_eq!(r_missing.status, CleanItemStatus::SkippedMissing);

        // Corrupted / non-git directory flagged `is_git = true` must fail-closed
        let broken = tmp.path().join("broken-git");
        fs::create_dir_all(broken.join("target")).unwrap();
        fs::write(broken.join("Cargo.toml"), "[package]\nname=\"broken\"\n").unwrap();
        fs::write(broken.join("target/a.bin"), vec![1u8; 16]).unwrap();
        let r_fail_closed = clean_artifact_target("p2", "wt2", &broken, "target", true);
        assert_eq!(r_fail_closed.status, CleanItemStatus::SkippedUnsafe);
        assert!(broken.join("target/a.bin").is_file());
    }

    #[test]
    fn handles_chinese_paths_and_empty_artifact_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("中文项目 空间测试");
        fs::create_dir_all(repo.join("target")).unwrap();
        fs::write(repo.join("Cargo.toml"), "[package]\nname=\"cn\"\n").unwrap();

        let input = StorageProjectInput {
            project_id: "p-cn".to_owned(),
            project_name: "中文项目 空间测试".to_owned(),
            is_git: false,
            worktrees: vec![StorageWorktreeInput {
                id: "wt-cn".to_owned(),
                name: "中文项目 空间测试".to_owned(),
                path: repo.clone(),
                branch: None,
                is_main: true,
            }],
        };

        let scan = inspect_projects_storage_with_caches(&[input], "project", Vec::new());
        assert_eq!(scan.groups.len(), 1);
        assert_eq!(scan.groups[0].artifacts.len(), 1);
        assert_eq!(scan.groups[0].artifacts[0].size_bytes, 0);
        assert!(!scan.groups[0].artifacts[0].full_path.starts_with(r"\\?\"));

        let res = clean_artifact_target("p-cn", "wt-cn", &repo, "target", false);
        assert_eq!(res.status, CleanItemStatus::Deleted);
        assert_eq!(res.freed_bytes, 0);
        assert!(!repo.join("target").exists());
    }

    #[cfg(windows)]
    #[test]
    fn clean_skips_in_use_cargo_lock_and_shallow_exe_via_bfs() {
        use std::os::windows::fs::OpenOptionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("locked-demo");
        fs::create_dir_all(repo.join("target")).unwrap();
        fs::write(repo.join("Cargo.toml"), "[package]\nname=\"locked-demo\"\n").unwrap();
        let lock_path = repo.join("target/.cargo-lock");
        fs::write(&lock_path, "locked").unwrap();

        let held = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(1 | 2)
            .open(&lock_path)
            .unwrap();

        let res = clean_artifact_target("p1", "wt1", &repo, "target", false);
        assert_eq!(res.status, CleanItemStatus::SkippedInUse);
        assert!(repo.join("target").exists());
        drop(held);
        fs::remove_file(&lock_path).unwrap();

        // Construct 60 nested DLLs inside `target/aaa_nested/` plus 1 shallow locked EXE at
        // `target/zzz_app.exe`. True BFS must inspect depth-0 files before depth-1 dirs, so
        // `zzz_app.exe` is detected within MAX_IN_USE_PROBES (48).
        let nested = repo.join("target").join("aaa_nested");
        fs::create_dir_all(&nested).unwrap();
        for i in 0..60 {
            fs::write(nested.join(format!("mod_{i:02}.dll")), b"dll").unwrap();
        }
        let shallow_exe = repo.join("target").join("zzz_app.exe");
        fs::write(&shallow_exe, b"exe").unwrap();
        let _held_exe = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(1 | 2)
            .open(&shallow_exe)
            .unwrap();

        let res_bfs = clean_artifact_target("p1", "wt1", &repo, "target", false);
        assert_eq!(
            res_bfs.status,
            CleanItemStatus::SkippedInUse,
            "BFS probe must catch shallow locked executable even with 60 nested DLLs"
        );
        assert!(repo.join("target").exists());
    }

    #[cfg(windows)]
    #[test]
    fn clean_removes_junction_without_deleting_external_target_files() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("junction-demo");
        let external = tmp.path().join("external-store");
        fs::create_dir_all(repo.join("node_modules")).unwrap();
        fs::create_dir_all(&external).unwrap();
        fs::write(repo.join("package.json"), r#"{"name":"junction-demo"}"#).unwrap();
        fs::write(repo.join("node_modules/local.js"), "local").unwrap();
        fs::write(external.join("precious.txt"), "must survive").unwrap();

        let link_inside = repo.join("node_modules").join("linked-pkg");
        let out = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &link_inside.to_string_lossy(),
                &external.to_string_lossy(),
            ])
            .output()
            .expect("mklink /J should run");
        assert!(out.status.success(), "mklink /J failed: {:?}", out);

        let top_junction = repo.join("dist");
        let out2 = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &top_junction.to_string_lossy(),
                &external.to_string_lossy(),
            ])
            .output()
            .expect("mklink /J should run");
        assert!(out2.status.success(), "mklink /J top failed: {:?}", out2);

        let r_top = clean_artifact_target("p1", "wt1", &repo, "dist", false);
        assert_eq!(r_top.status, CleanItemStatus::SkippedUnsafe);
        assert!(external.join("precious.txt").is_file());

        let r_nm = clean_artifact_target("p1", "wt1", &repo, "node_modules", false);
        assert_eq!(r_nm.status, CleanItemStatus::Deleted);
        assert!(!repo.join("node_modules").exists());
        assert!(
            external.join("precious.txt").is_file(),
            "files behind NTFS junction must never be deleted"
        );
    }
}
