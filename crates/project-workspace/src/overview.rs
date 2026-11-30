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
