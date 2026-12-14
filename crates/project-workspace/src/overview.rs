use super::paths::{
    file_mtime_ms, ignored_dir, is_sensitive_name, now_iso, safe_resolve_inside, MAX_DOC_BYTES,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const MAX_TREE_DEPTH: usize = 3;
const MAX_TREE_NODES: usize = 120;
const MAX_MD_DEPTH: usize = 4;
const MAX_MD_FILES: usize = 120;
const MAX_LANG_FILES: usize = 4000;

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
        "AGENTS.MD" | "CLAUDE.MD" | "GEMINI.MD" | "REVIEW.MD" | "CONTRIBUTING.MD" | "SECURITY.MD"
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

fn is_test_filename(lower: &str) -> bool {
    lower.contains(".test.")
        || lower.contains(".spec.")
        || lower.ends_with("_test.rs")
        || lower.ends_with("_test.go")
        || (lower.starts_with("test_") && lower.ends_with(".py"))
}

struct OverviewWalkState {
    tree_nodes: usize,
    total_files: usize,
    test_files: usize,
    lang_counts: HashMap<&'static str, usize>,
    docs: Vec<ProjectDocEntry>,
    results: Vec<DetectedResultRef>,
}

/// Single-pass directory walk combining tree construction, immediate file counts,
/// language statistics, test file detection, and markdown doc indexing (3× fewer syscalls).
fn walk_overview_single_pass(
    dir: &Path,
    depth: usize,
    rel_prefix: &str,
    build_tree: bool,
    state: &mut OverviewWalkState,
) -> (Vec<ProjectDirNode>, usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    let mut immediate_count = 0usize;
    let mut filtered: Vec<(fs::DirEntry, bool /* is_dir */, String)> = Vec::new();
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
        immediate_count += 1;
        if name.starts_with('.') && name != ".github" {
            continue;
        }
        if ft.is_dir() || ft.is_file() {
            filtered.push((entry, ft.is_dir(), name));
        }
    }

    if build_tree {
        filtered.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
    }

    let mut tree_out = Vec::new();

    for (entry, is_dir, name) in filtered {
        let rel = if rel_prefix.is_empty() {
            name.clone()
        } else {
            format!("{rel_prefix}/{name}")
        };
        if is_dir {
            let tree_depth = depth + 1;
            let include_node = build_tree && state.tree_nodes < MAX_TREE_NODES;
            if include_node {
                state.tree_nodes += 1;
            }
            let recurse_tree = include_node && tree_depth < MAX_TREE_DEPTH;
            let recurse_stats =
                depth < 6 && (state.total_files < MAX_LANG_FILES || state.docs.len() < MAX_MD_FILES);
            let full = entry.path();
            let (children_opt, child_count) = if recurse_tree || recurse_stats {
                let (child_nodes, cnt) = walk_overview_single_pass(
                    &full,
                    depth + 1,
                    &rel,
                    recurse_tree,
                    state,
                );
                (if recurse_tree { Some(child_nodes) } else { None }, cnt)
            } else if include_node {
                // Only count immediate children for leaf tree nodes whose stats budget is exhausted.
                let cnt = fs::read_dir(&full)
                    .map(|rd| {
                        rd.flatten()
                            .filter(|e| {
                                let n = e.file_name().to_string_lossy().to_string();
                                !e.file_type().map_or(true, |t| t.is_symlink())
                                    && !ignored_dir(&n)
                                    && !is_sensitive_name(&n)
                            })
                            .count()
                    })
                    .unwrap_or(0);
                (None, cnt)
            } else {
                (None, 0)
            };
            if include_node {
                tree_out.push(ProjectDirNode {
                    name,
                    path: rel,
                    kind: "dir",
                    file_count: Some(child_count),
                    children: children_opt,
                });
            }
        } else {
            let tree_depth = depth + 1;
            if build_tree && tree_depth <= 2 && state.tree_nodes < MAX_TREE_NODES {
                state.tree_nodes += 1;
                tree_out.push(ProjectDirNode {
                    name: name.clone(),
                    path: rel.clone(),
                    kind: "file",
                    file_count: None,
                    children: None,
                });
            }
            let lower = name.to_ascii_lowercase();
            if state.total_files < MAX_LANG_FILES {
                state.total_files += 1;
                if let Some(lang) = ext_language(&name) {
                    *state.lang_counts.entry(lang).or_insert(0) += 1;
                }
                if is_test_filename(&lower) {
                    state.test_files += 1;
                }
            }
            if depth <= MAX_MD_DEPTH
                && state.docs.len() < MAX_MD_FILES
                && (lower.ends_with(".md") || lower.ends_with(".mdx"))
            {
                if let Ok(meta) = entry.metadata() {
                    let mtime_ms = file_mtime_ms(&meta);
                    let category = categorize_doc(&rel);
                    state.docs.push(ProjectDocEntry {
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
                        state.results.push(DetectedResultRef {
                            path: rel,
                            name,
                            mtime_ms,
                        });
                    }
                }
            }
        }
    }
    (tree_out, immediate_count)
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

    let mut walk_state = OverviewWalkState {
        tree_nodes: 0,
        total_files: 0,
        test_files: 0,
        lang_counts: HashMap::new(),
        docs: Vec::new(),
        results: Vec::new(),
    };
    let (tree, _) = walk_overview_single_pass(root, 0, "", true, &mut walk_state);
    let total_files = walk_state.total_files;
    let test_files_count = walk_state.test_files;
    let lang_counts = walk_state.lang_counts;
    let mut docs = walk_state.docs;
    let detected_results = walk_state.results;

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

const MAX_FILE_PREVIEW_BYTES: usize = 256 * 1024;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

pub fn read_project_file(root: &Path, rel_path: &str) -> Result<ProjectDocContent, String> {
    let full = safe_resolve_inside(root, rel_path, false)?;
    let meta = fs::metadata(&full).map_err(|_| "PROJECT_DOC_UNAVAILABLE".to_owned())?;
    let mut handle = File::open(&full).map_err(|_| "PROJECT_DOC_UNAVAILABLE".to_owned())?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_FILE_PREVIEW_BYTES));
    handle
        .by_ref()
        .take(MAX_FILE_PREVIEW_BYTES as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "PROJECT_DOC_UNAVAILABLE".to_owned())?;
    // Reject obvious binary files (NUL byte in leading 4 KB).
    if buf.iter().take(4096).any(|&b| b == 0) {
        return Err("PROJECT_BINARY_FILE".to_owned());
    }
    Ok(ProjectDocContent {
        path: rel_path.replace('\\', "/"),
        name: full
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_owned(),
        content: String::from_utf8_lossy(&buf).to_string(),
        truncated: meta.len() > MAX_FILE_PREVIEW_BYTES as u64,
        size_bytes: meta.len(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectImageData {
    pub path: String,
    pub mime: String,
    pub data_url: String,
    pub size_bytes: u64,
}

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    if b != 0 && b != b'/' && b != b'\\' {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn normalize_rel_segments(base_dir: &str, target: &str) -> Option<String> {
    let mut stack: Vec<&str> = Vec::new();
    let combined_owned: String;
    let combined: &str = if let Some(from_root) = target.strip_prefix('/') {
        from_root
    } else if base_dir.is_empty() {
        target
    } else {
        combined_owned = format!("{base_dir}/{target}");
        &combined_owned
    };
    for seg in combined.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            stack.pop()?;
        } else {
            stack.push(seg);
        }
    }
    (!stack.is_empty()).then(|| stack.join("/"))
}

fn sniff_project_image_mime(bytes: &[u8], path: &Path) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("image/jpeg");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some("image/bmp");
    }
    if bytes.len() >= 4 && &bytes[..4] == b"\x00\x00\x01\x00" {
        return Some("image/x-icon");
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("svg") {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]);
        if head.contains("<svg") {
            return Some("image/svg+xml");
        }
    }
    None
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() { input[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if i + 1 < input.len() { TABLE[((triple >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if i + 2 < input.len() { TABLE[(triple & 0x3F) as usize] as char } else { '=' });
        i += 3;
    }
    out
}

pub fn read_project_image(
    root: &Path,
    doc_rel_path: Option<&str>,
    img_src: &str,
) -> Result<ProjectImageData, String> {
    let stripped = img_src
        .trim()
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    if stripped.is_empty()
        || stripped.contains('\0')
        || stripped.starts_with("http://")
        || stripped.starts_with("https://")
        || stripped.starts_with("data:")
    {
        return Err("PROJECT_IMAGE_UNAVAILABLE".to_owned());
    }
    let decoded = percent_decode_path(stripped).replace('\\', "/");
    let doc_dir = doc_rel_path
        .map(|d| d.replace('\\', "/"))
        .and_then(|d| d.rsplit_once('/').map(|(parent, _)| parent.to_owned()))
        .unwrap_or_default();

    let rel = normalize_rel_segments(&doc_dir, &decoded)
        .or_else(|| normalize_rel_segments("", decoded.trim_start_matches('/')))
        .ok_or_else(|| "PROJECT_PATH_REJECTED".to_owned())?;

    let full = safe_resolve_inside(root, &rel, false).or_else(|_| {
        // Fallback: try direct relative to project root when doc-relative failed
        let root_rel = normalize_rel_segments("", decoded.trim_start_matches('/'))
            .ok_or_else(|| "PROJECT_PATH_REJECTED".to_owned())?;
        safe_resolve_inside(root, &root_rel, false)
    })?;
    let meta = fs::metadata(&full).map_err(|_| "PROJECT_IMAGE_UNAVAILABLE".to_owned())?;
    if meta.len() == 0 || meta.len() > MAX_IMAGE_BYTES as u64 {
        return Err("PROJECT_IMAGE_TOO_LARGE".to_owned());
    }
    let mut handle = File::open(&full).map_err(|_| "PROJECT_IMAGE_UNAVAILABLE".to_owned())?;
    let mut buf = Vec::with_capacity(meta.len() as usize);
    handle
        .by_ref()
        .take((MAX_IMAGE_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| "PROJECT_IMAGE_UNAVAILABLE".to_owned())?;
    if buf.len() > MAX_IMAGE_BYTES {
        return Err("PROJECT_IMAGE_TOO_LARGE".to_owned());
    }
    let mime = sniff_project_image_mime(&buf, &full)
        .ok_or_else(|| "PROJECT_IMAGE_UNAVAILABLE".to_owned())?;
    let data_url = format!("data:{mime};base64,{}", encode_base64(&buf));
    Ok(ProjectImageData {
        path: rel,
        mime: mime.to_owned(),
        data_url,
        size_bytes: buf.len() as u64,
    })
}
