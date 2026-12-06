//! Built-in zero-dependency L2 architectural circular-dependency scanner (Tarjan SCC).
//! Scans TS/TSX/JS relative imports and Rust intra-crate module graphs so L2 checks
//! still deliver real structural protection even when `deslop-please` is not installed.

use crate::models::{DiagnosticSeverity, GovernanceDiagnostic, GovernanceLayer};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const MAX_SCAN_FILES: usize = 2500;
const MAX_FILE_BYTES: u64 = 512 * 1024;

static JS_FROM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(?:import|export)\s+(?:type\s+)?[^;]{1,600}?\bfrom\s+['"](\.[^'"]+)['"]"#)
        .expect("valid JS_FROM_RE")
});
static JS_SIDE_EFFECT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bimport\s+['"](\.[^'"]+)['"]"#).expect("valid JS_SIDE_EFFECT_RE")
});
static JS_REQUIRE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\brequire\(\s*['"](\.[^'"]+)['"]\s*\)"#).expect("valid JS_REQUIRE_RE")
});
static RUST_CRATE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bcrate::([a-z0-9_]+)").expect("valid RUST_CRATE_RE")
});
static RUST_CRATE_GROUP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bcrate::\{([^}]{1,400})\}").expect("valid RUST_CRATE_GROUP_RE")
});
static RUST_SUPER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bsuper::([a-z0-9_]+)").expect("valid RUST_SUPER_RE")
});
static RUST_SUPER_GROUP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bsuper::\{([^}]{1,400})\}").expect("valid RUST_SUPER_GROUP_RE")
});

fn ignored_scan_dir(name: &str) -> bool {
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
            | "coverage"
            | "__pycache__"
            | ".venv"
            | "venv"
            | "vendor"
            | "artifacts"
            | "tmp"
    )
}

fn find_sccs(nodes: &[String], edges: &BTreeMap<String, Vec<String>>) -> Vec<Vec<String>> {
    struct State<'a> {
        edges: &'a BTreeMap<String, Vec<String>>,
        next_index: usize,
        index: HashMap<String, usize>,
        low: HashMap<String, usize>,
        on_stack: BTreeSet<String>,
        stack: Vec<String>,
        cycles: Vec<Vec<String>>,
    }

    fn visit(node: &str, st: &mut State<'_>) {
        let idx = st.next_index;
        st.next_index += 1;
        st.index.insert(node.to_owned(), idx);
        st.low.insert(node.to_owned(), idx);
        st.stack.push(node.to_owned());
        st.on_stack.insert(node.to_owned());

        if let Some(neighbors) = st.edges.get(node) {
            for target in neighbors {
                if !st.index.contains_key(target) {
                    visit(target, st);
                    let t_low = st.low[target];
                    let n_low = st.low[node];
                    st.low.insert(node.to_owned(), n_low.min(t_low));
                } else if st.on_stack.contains(target) {
                    let t_idx = st.index[target];
                    let n_low = st.low[node];
                    st.low.insert(node.to_owned(), n_low.min(t_idx));
                }
            }
        }

        if st.low[node] == st.index[node] {
            let mut comp = Vec::new();
            while let Some(member) = st.stack.pop() {
                st.on_stack.remove(&member);
                let done = member == node;
                comp.push(member);
                if done {
                    break;
                }
            }
            if comp.len() > 1 {
                comp.sort();
                st.cycles.push(comp);
            }
        }
    }

    let mut st = State {
        edges,
        next_index: 0,
        index: HashMap::new(),
        low: HashMap::new(),
        on_stack: BTreeSet::new(),
        stack: Vec::new(),
        cycles: Vec::new(),
    };

    for node in nodes {
        if !st.index.contains_key(node) {
            visit(node, &mut st);
        }
    }
    st.cycles
}

/// Attempts to consume a Rust character literal (`'a'`, `'\''`, `'\u{1F600}'`) starting at `i` (`bytes[i] == b'\''`).
/// Returns the byte length of the literal if valid, or `None` if `'` begins a Rust lifetime (`'static`, `'a`).
fn match_rust_char_literal(src: &str, i: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(i) != Some(&b'\'') {
        return None;
    }
    let next = *bytes.get(i + 1)?;
    if next == b'\n' || next == b'\r' || next == b'\'' {
        return None;
    }
    if next == b'\\' {
        let limit = (i + 14).min(bytes.len());
        let mut j = i + 2;
        if j < limit {
            j += 1; // Consume the escaped char (handles '\'' without terminating early).
        }
        while j < limit {
            if bytes[j] == b'\n' || bytes[j] == b'\r' {
                return None;
            }
            if bytes[j] == b'\'' {
                return Some(j - i + 1);
            }
            j += 1;
        }
        return None;
    }
    let ch = src[i + 1..].chars().next()?;
    let close = i + 1 + ch.len_utf8();
    if bytes.get(close) == Some(&b'\'') {
        Some(close - i + 1)
    } else {
        None
    }
}

/// Attempts to consume a Rust raw string literal (`r"..."`, `r#"..."#`) starting at `i`.
fn match_rust_raw_string(src: &str, i: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(i) != Some(&b'r') {
        return None;
    }
    // Must not be part of an identifier (e.g. `str"..."`).
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return None;
    }
    let mut j = i + 1;
    let mut hashes = 0usize;
    while bytes.get(j) == Some(&b'#') {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    j += 1;
    while j < bytes.len() {
        if bytes[j] == b'"' {
            let mut k = 0usize;
            while k < hashes && bytes.get(j + 1 + k) == Some(&b'#') {
                k += 1;
            }
            if k == hashes {
                return Some(j + 1 + hashes - i);
            }
        }
        j += 1;
    }
    Some(bytes.len() - i)
}

/// Strips `//` line comments and `/* ... */` block comments while preserving string literals.
/// When `is_rust` is true, Rust lifetimes (`'static`, `'a`) are never mistaken for string quotes.
fn strip_comments(src: &str, is_rust: bool) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut in_line_comment = false;
    let mut block_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if in_line_comment {
            if b == b'\n' {
                in_line_comment = false;
                out.push('\n');
            }
            i += 1;
            continue;
        }
        if block_depth > 0 {
            if is_rust && b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                block_depth += 1;
                i += 2;
            } else if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                block_depth -= 1;
                if block_depth == 0 {
                    out.push(' ');
                }
                i += 2;
            } else {
                if b == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        if let Some(q) = quote {
            // Preserve UTF-8 multi-byte sequences intact by copying full char when non-ASCII.
            if b >= 0x80 {
                if let Some(ch) = src[i..].chars().next() {
                    out.push(ch);
                    i += ch.len_utf8();
                    escaped = false;
                    continue;
                }
            }
            out.push(b as char);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            block_depth = 1;
            i += 2;
            continue;
        }
        if is_rust {
            if b == b'r' {
                if let Some(len) = match_rust_raw_string(src, i) {
                    out.push_str(&src[i..i + len]);
                    i += len;
                    continue;
                }
            }
            if b == b'\'' {
                if let Some(len) = match_rust_char_literal(src, i) {
                    out.push_str(&src[i..i + len]);
                    i += len;
                } else {
                    out.push('\'');
                    i += 1;
                }
                continue;
            }
            if b == b'"' {
                quote = Some(b'"');
                escaped = false;
                out.push('"');
                i += 1;
                continue;
            }
        } else if b == b'"' || b == b'\'' || b == b'`' {
            quote = Some(b);
            escaped = false;
            out.push(b as char);
            i += 1;
            continue;
        }
        if b >= 0x80 {
            if let Some(ch) = src[i..].chars().next() {
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
        }
        out.push(b as char);
        i += 1;
    }
    out
}

/// Truncates top-level `#[cfg(test)]` modules AFTER comment stripping so string literals
/// or comments mentioning `"#[cfg(test)]"` never prematurely cut off production code.
fn strip_rust_cfg_test(cleaned: &str) -> String {
    let mut out = String::with_capacity(cleaned.len());
    for line in cleaned.lines() {
        if line.trim_start().starts_with("#[cfg(test)]") {
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn walk_code_files(root: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 8 || out.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_SCAN_FILES {
            return;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if ignored_scan_dir(&name) || (name.starts_with('.') && depth == 0) {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            walk_code_files(root, &path, depth + 1, out);
        } else if ft.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if matches!(ext, "ts" | "tsx" | "mts" | "js" | "jsx" | "mjs" | "cjs") {
                    out.push(path);
                }
            }
        }
    }
}

fn rel_slash(root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(root)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
}

fn append_ext(base: &Path, ext: &str) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(".");
    os.push(ext);
    PathBuf::from(os)
}

fn resolve_js_import(from: &Path, spec: &str) -> Option<PathBuf> {
    let parent = from.parent()?;
    let joined = parent.join(spec);
    let mut candidates = vec![
        joined.clone(),
        append_ext(&joined, "ts"),
        append_ext(&joined, "tsx"),
        append_ext(&joined, "mts"),
        append_ext(&joined, "js"),
        append_ext(&joined, "jsx"),
        append_ext(&joined, "mjs"),
        append_ext(&joined, "cjs"),
        joined.join("index.ts"),
        joined.join("index.tsx"),
        joined.join("index.mts"),
        joined.join("index.js"),
        joined.join("index.jsx"),
        joined.join("index.mjs"),
    ];
    // Handle TypeScript NodeNext `.js`/`.mjs` specifiers pointing to `.ts`/`.tsx`/`.mts` source files.
    if let Some(ext) = joined.extension().and_then(|e| e.to_str()) {
        if ext == "js" || ext == "mjs" {
            candidates.push(joined.with_extension("ts"));
            candidates.push(joined.with_extension("tsx"));
            candidates.push(joined.with_extension("mts"));
        }
    }
    for c in candidates {
        if c.is_file() {
            return fs::canonicalize(&c).ok().or(Some(c));
        }
    }
    None
}

fn scan_js_ts_cycles(root: &Path) -> Vec<GovernanceDiagnostic> {
    let mut files = Vec::new();
    walk_code_files(root, root, 0, &mut files);
    if files.is_empty() {
        return Vec::new();
    }
    let canon_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut node_set = BTreeSet::new();
    let mut canon_files = Vec::new();
    for f in files {
        let cf = fs::canonicalize(&f).unwrap_or(f);
        if let Some(rel) = rel_slash(&canon_root, &cf) {
            node_set.insert(rel.clone());
            canon_files.push((rel, cf));
        }
    }

    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (from_rel, full) in &canon_files {
        let Ok(meta) = fs::metadata(full) else {
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(raw) = fs::read_to_string(full) else {
            continue;
        };
        let clean = strip_comments(&raw, false);
        let mut deps = BTreeSet::new();
        for re in [&*JS_FROM_RE, &*JS_SIDE_EFFECT_RE, &*JS_REQUIRE_RE] {
            for cap in re.captures_iter(&clean) {
                if let Some(s) = cap.get(1).map(|m| m.as_str()) {
                    if let Some(target) = resolve_js_import(full, s) {
                        if let Some(to_rel) = rel_slash(&canon_root, &target) {
                            if node_set.contains(&to_rel) && &to_rel != from_rel {
                                deps.insert(to_rel);
                            }
                        }
                    }
                }
            }
        }
        edges.insert(from_rel.clone(), deps.into_iter().collect());
    }

    let nodes: Vec<String> = node_set.into_iter().collect();
    find_sccs(&nodes, &edges)
        .into_iter()
        .map(|cycle| GovernanceDiagnostic {
            tool_id: "builtin-cycle-scan".to_owned(),
            layer: GovernanceLayer::L2,
            severity: DiagnosticSeverity::Error,
            rule_id: Some("module-cycle".to_owned()),
            file: cycle.first().cloned(),
            line: Some(1),
            column: None,
            message: format!("检测到 JS/TS 模块循环依赖：{}", cycle.join(" -> ")),
        })
        .collect()
}

fn find_rust_src_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if root.join("src").is_dir() && root.join("Cargo.toml").is_file() {
        dirs.push(root.join("src"));
    }
    for sub in ["crates", "src-tauri"] {
        let p = root.join(sub);
        if p.join("src").is_dir() && p.join("Cargo.toml").is_file() {
            dirs.push(p.join("src"));
        } else if p.is_dir() {
            if let Ok(entries) = fs::read_dir(&p) {
                for e in entries.flatten() {
                    let candidate = e.path();
                    if candidate.join("src").is_dir() && candidate.join("Cargo.toml").is_file() {
                        dirs.push(candidate.join("src"));
                    }
                }
            }
        }
    }
    dirs
}

fn collect_rs_recursive(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 {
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
        let p = entry.path();
        if ft.is_dir() {
            collect_rs_recursive(&p, depth + 1, out);
        } else if ft.is_file() && p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

fn scan_rust_crate_dir(root: &Path, src_dir: &Path) -> Vec<GovernanceDiagnostic> {
    let Ok(entries) = fs::read_dir(src_dir) else {
        return Vec::new();
    };
    // Maps top-level module name -> (entry_file, vec of (path, is_top_level_direct_child_of_crate)).
    let mut mod_files: BTreeMap<String, (PathBuf, Vec<(PathBuf, bool)>)> = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_file() && name.ends_with(".rs") && name != "lib.rs" && name != "main.rs" {
            let m = name.trim_end_matches(".rs").to_owned();
            let entry_tuple = mod_files
                .entry(m)
                .or_insert_with(|| (path.clone(), Vec::new()));
            entry_tuple.0 = path.clone();
            entry_tuple.1.push((path, true));
        } else if path.is_dir() {
            let mod_rs = path.join("mod.rs");
            let sibling_rs = src_dir.join(format!("{name}.rs"));
            if mod_rs.is_file() || sibling_rs.is_file() {
                let mut inner = Vec::new();
                collect_rs_recursive(&path, 0, &mut inner);
                let primary = if mod_rs.is_file() {
                    mod_rs.clone()
                } else {
                    sibling_rs
                };
                let entry_tuple = mod_files
                    .entry(name)
                    .or_insert_with(|| (primary, Vec::new()));
                for f in inner {
                    // Only `mod.rs` is a direct child of crate root; nested submodules' `super::`
                    // refers to their parent module, NOT top-level crate siblings.
                    let is_root_child = f == mod_rs;
                    entry_tuple.1.push((f, is_root_child));
                }
            }
        }
    }

    let mod_set: BTreeSet<String> = mod_files.keys().cloned().collect();
    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (mod_name, (_, files)) in &mod_files {
        let mut deps = BTreeSet::new();
        for (f, is_root_child) in files {
            let Ok(raw) = fs::read_to_string(f) else {
                continue;
            };
            let stripped = strip_comments(&raw, true);
            let clean = strip_rust_cfg_test(&stripped);
            let mut single_res: Vec<&Regex> = vec![&RUST_CRATE_RE];
            let mut group_res: Vec<&Regex> = vec![&RUST_CRATE_GROUP_RE];
            if *is_root_child {
                single_res.push(&RUST_SUPER_RE);
                group_res.push(&RUST_SUPER_GROUP_RE);
            }
            for re in single_res {
                for cap in re.captures_iter(&clean) {
                    if let Some(m) = cap.get(1) {
                        let target = m.as_str();
                        if mod_set.contains(target) && target != mod_name {
                            deps.insert(target.to_owned());
                        }
                    }
                }
            }
            for re in group_res {
                for cap in re.captures_iter(&clean) {
                    if let Some(group) = cap.get(1) {
                        for part in group.as_str().split(',') {
                            let ident = part
                                .trim()
                                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                                .next()
                                .unwrap_or("");
                            if mod_set.contains(ident) && ident != mod_name {
                                deps.insert(ident.to_owned());
                            }
                        }
                    }
                }
            }
        }
        edges.insert(mod_name.clone(), deps.into_iter().collect());
    }

    let nodes: Vec<String> = mod_set.into_iter().collect();
    let crate_rel = rel_slash(root, src_dir).unwrap_or_else(|| "src".to_owned());
    find_sccs(&nodes, &edges)
        .into_iter()
        .map(|cycle| {
            let file = cycle
                .first()
                .and_then(|m| mod_files.get(m))
                .and_then(|(entry_path, _)| rel_slash(root, entry_path))
                .or_else(|| cycle.first().map(|m| format!("{crate_rel}/{m}.rs")));
            GovernanceDiagnostic {
                tool_id: "builtin-cycle-scan".to_owned(),
                layer: GovernanceLayer::L2,
                severity: DiagnosticSeverity::Error,
                rule_id: Some("module-cycle".to_owned()),
                file,
                line: Some(1),
                column: None,
                message: format!("检测到 Rust Crate ({crate_rel}) 循环依赖：{}", cycle.join(" -> ")),
            }
        })
        .collect()
}

pub fn scan_circular_dependencies(worktree: &Path) -> Vec<GovernanceDiagnostic> {
    let mut diags = scan_js_ts_cycles(worktree);
    for src_dir in find_rust_src_dirs(worktree) {
        diags.extend(scan_rust_crate_dir(worktree, &src_dir));
    }
    diags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_ts_and_rust_cycles() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
        fs::write(src.join("a.ts"), "import { b } from './b';\nexport const a = b;\n").unwrap();
        fs::write(src.join("b.ts"), "import { a } from './a';\nexport const b = a;\n").unwrap();
        fs::write(src.join("mod_x.rs"), "use crate::mod_y::Y;\n").unwrap();
        fs::write(src.join("mod_y.rs"), "use crate::mod_x::X;\n").unwrap();

        let diags = scan_circular_dependencies(tmp.path());
        assert_eq!(diags.len(), 2);
        assert!(diags.iter().any(|d| d.message.contains("JS/TS")));
        assert!(diags.iter().any(|d| d.message.contains("Rust")));
    }

    #[test]
    fn handles_dotted_ts_names_side_effect_imports_comments_and_nested_rust_super() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("foo")).unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();

        // Dotted TS filename + `export const` preceding a side-effect import must still detect cycle!
        fs::write(
            src.join("alpha.service.ts"),
            "export const x = 1;\nimport './beta.service';\nimport { ok } from './leaf';\n",
        )
        .unwrap();
        fs::write(
            src.join("beta.service.ts"),
            "/* comment import './leaf' */\nimport './alpha.service';\n",
        )
        .unwrap();
        fs::write(src.join("leaf.ts"), "export const ok = 1;\n").unwrap();

        // Rust nested `src/foo/child.rs` using `super::baz` refers to `foo::baz`, NOT top-level `crate::baz`!
        fs::write(src.join("baz.rs"), "use crate::foo::Item;\n").unwrap();
        fs::write(src.join("foo/mod.rs"), "pub struct Item;\nmod child;\nmod baz;\n").unwrap();
        fs::write(src.join("foo/baz.rs"), "pub fn inner() {}\n").unwrap();
        fs::write(src.join("foo/child.rs"), "use super::baz::inner;\n#[cfg(test)]\nmod t { use crate::baz; }\n").unwrap();

        let diags = scan_circular_dependencies(tmp.path());
        assert_eq!(diags.len(), 1, "only TS dotted cycle expected, got: {diags:?}");
        assert!(diags[0].message.contains("alpha.service.ts"));
        assert!(diags[0].message.contains("beta.service.ts"));
    }

    #[test]
    fn rust_lifetimes_and_cfg_test_strings_do_not_break_comment_stripping() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(tmp.path().join("Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();

        // Odd number of `'static` lifetimes + `"#[cfg(test)]"` string literal + subsequent comments
        // mentioning `crate::mod_b` must NOT trigger a false cycle!
        fs::write(
            src.join("mod_a.rs"),
            "pub const TAG: &'static str = \"#[cfg(test)]\";\n\
             /// See crate::mod_b::B for downstream consumer.\n\
             /* also crate::mod_b::Helper */\n\
             pub fn quote_char() -> char { '\\'' }\n",
        )
        .unwrap();
        fs::write(
            src.join("mod_b.rs"),
            "use crate::mod_a::TAG;\npub fn b() -> &'static str { TAG }\n",
        )
        .unwrap();

        let diags = scan_circular_dependencies(tmp.path());
        assert!(
            diags.is_empty(),
            "lifetimes and comments must not produce false Rust cycles, got: {diags:?}"
        );

        // Now add a real cycle AFTER the lifetime & string literal — it MUST still be detected!
        fs::write(
            src.join("mod_a.rs"),
            "pub const TAG: &'static str = \"#[cfg(test)]\";\n\
             use crate::mod_b::b;\n",
        )
        .unwrap();
        let diags2 = scan_circular_dependencies(tmp.path());
        assert_eq!(diags2.len(), 1, "real cycle after lifetime/string must be detected");
    }
}
