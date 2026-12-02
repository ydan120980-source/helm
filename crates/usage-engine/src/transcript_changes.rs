use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};

const PATCH: &str = "*** Begin Patch";
const LCS_CELLS: usize = 40_000;
const CONTEXT: usize = 3;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Add,
    Delete,
    Edit,
    Write,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub kind: ChangeKind,
    pub added: usize,
    pub removed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptChange {
    pub files: Vec<ChangedFile>,
    pub diff: String,
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('\n').map(|line| {
        if let Some(line) = line.strip_suffix('\n') {
            line.strip_suffix('\r').unwrap_or(line)
        } else {
            line
        }
    })
}

pub fn diff_lines(before: &str, after: &str) -> Vec<String> {
    let left: Vec<_> = lines(before).collect();
    let right: Vec<_> = lines(after).collect();
    let start = left
        .iter()
        .zip(&right)
        .take_while(|(left, right)| left == right)
        .count();
    let common_end = left[start..]
        .iter()
        .rev()
        .zip(right[start..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let left_end = left.len() - common_end;
    let right_end = right.len() - common_end;
    let mut diff: Vec<_> = left[start.saturating_sub(CONTEXT)..start]
        .iter()
        .map(|line| format!(" {line}"))
        .collect();
    let removed = &left[start..left_end];
    let added = &right[start..right_end];
    if !removed.is_empty()
        && !added.is_empty()
        && removed.len().saturating_mul(added.len()) <= LCS_CELLS
    {
        let width = added.len() + 1;
        let mut scores = vec![0u16; (removed.len() + 1) * width];
        for (row, before) in removed.iter().enumerate().rev() {
            for (column, after) in added.iter().enumerate().rev() {
                scores[row * width + column] = if before == after {
                    scores[(row + 1) * width + column + 1] + 1
                } else {
                    scores[(row + 1) * width + column].max(scores[row * width + column + 1])
                };
            }
        }
        let (mut row, mut column) = (0, 0);
        while row < removed.len() || column < added.len() {
            if row < removed.len() && column < added.len() && removed[row] == added[column] {
                diff.push(format!(" {}", removed[row]));
                row += 1;
                column += 1;
            } else if row < removed.len()
                && (column == added.len()
                    || scores[(row + 1) * width + column] >= scores[row * width + column + 1])
            {
                diff.push(format!("-{}", removed[row]));
                row += 1;
            } else {
                diff.push(format!("+{}", added[column]));
                column += 1;
            }
        }
    } else {
        diff.extend(removed.iter().map(|line| format!("-{line}")));
        diff.extend(added.iter().map(|line| format!("+{line}")));
    }
    diff.extend(
        left[left_end..(left_end + CONTEXT).min(left.len())]
            .iter()
            .map(|line| format!(" {line}")),
    );
    diff
}

struct Section {
    path: String,
    kind: ChangeKind,
    to: Option<String>,
    lines: Vec<String>,
}

fn assemble(sections: impl IntoIterator<Item = Section>) -> TranscriptChange {
    let mut files = Vec::new();
    let mut diff = String::new();
    for Section {
        path,
        kind,
        to,
        lines,
    } in sections
    {
        if !files.is_empty() {
            diff.push('\n');
        }
        diff.push_str("*** ");
        diff.push_str(&path);
        let (mut added, mut removed) = (0, 0);
        for line in lines {
            added += usize::from(line.starts_with('+'));
            removed += usize::from(line.starts_with('-'));
            diff.push('\n');
            diff.push_str(&line);
        }
        files.push(ChangedFile {
            path,
            kind,
            added,
            removed,
            to,
        });
    }
    TranscriptChange { files, diff }
}

fn diff_line(line: &str) -> bool {
    line.starts_with("@@") || line.starts_with(['+', '-', ' '])
}

pub fn from_patch(text: &str) -> Option<TranscriptChange> {
    let (_, body) = text.split_once(PATCH)?;
    let mut sections: Vec<Section> = Vec::new();
    for line in lines(body) {
        if line.starts_with("*** End Patch") {
            break;
        }
        if let Some((kind, name)) = [
            ("*** Add File: ", ChangeKind::Add),
            ("*** Delete File: ", ChangeKind::Delete),
            ("*** Update File: ", ChangeKind::Edit),
        ]
        .into_iter()
        .find_map(|(head, kind)| {
            line.strip_prefix(head)
                .filter(|name| !name.is_empty())
                .map(|name| (kind, name))
        }) {
            sections.push(Section {
                path: name.trim().to_owned(),
                kind,
                to: None,
                lines: Vec::new(),
            });
        } else if let Some(current) = sections.last_mut() {
            if let Some(destination) = line
                .strip_prefix("*** Move to: ")
                .filter(|value| !value.is_empty())
            {
                current.to = Some(destination.trim().to_owned()).filter(|value| !value.is_empty());
            } else if !line.starts_with("*** ") && diff_line(line) {
                current.lines.push(line.to_owned());
            }
        }
    }
    (!sections.is_empty()).then(|| assemble(sections))
}

fn text_fields<'a>(
    value: &'a Value,
    before: &[&str],
    after: &[&str],
) -> Option<(&'a str, &'a str)> {
    let first_text = |fields: &[&str]| {
        fields
            .iter()
            .find_map(|key| value.get(*key).and_then(Value::as_str))
    };
    Some((first_text(before)?, first_text(after)?))
}

const PATH_KEYS: &[&str] = &[
    "file_path",
    "filePath",
    "path",
    "Path",
    "TargetFile",
    "target_file",
    "targetFile",
    "AbsolutePath",
    "absolute_path",
    "notebook_path",
    "target_notebook",
    "filepath",
    "file",
];

const OLD_KEYS: &[&str] = &[
    "old_string",
    "oldString",
    "old_str",
    "oldStr",
    "old_text",
    "oldText",
    "Target",
    "target",
    "TargetContent",
    "target_content",
    "search",
    "before",
    "original",
];

const NEW_KEYS: &[&str] = &[
    "new_string",
    "newString",
    "new_str",
    "newStr",
    "new_text",
    "newText",
    "Replacement",
    "replacement",
    "ReplacementContent",
    "replacement_content",
    "replace",
    "after",
    "new_source",
    "newSource",
];

const WRITE_KEYS: &[&str] = &[
    "content",
    "Content",
    "contents",
    "Contents",
    "CodeContent",
    "code_content",
    "file_text",
    "fileText",
    "text",
    "Text",
    "new_source",
    "newSource",
    "body",
];

const HUNK_LIST_KEYS: &[&str] = &[
    "edits",
    "ReplacementChunks",
    "replacement_chunks",
    "replacements",
    "hunks",
    "changes",
];

fn first_path<'a>(value: &'a Value) -> Option<&'a str> {
    PATH_KEYS
        .iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .filter(|path| !path.is_empty())
}

fn first_text_key<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value.get(*key).filter(|v| !v.is_null()).and_then(Value::as_str))
}

fn is_abs_path(path: &str) -> bool {
    path.starts_with('/')
        || path.starts_with('\\')
        || matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic())
}

fn join_cwd_path(cwd: Option<&str>, raw: &str) -> String {
    let trimmed = raw.trim();
    let Some(cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) else {
        return trimmed.to_owned();
    };
    if is_abs_path(trimmed) {
        return trimmed.to_owned();
    }
    let base = cwd.trim_end_matches(['/', '\\']);
    let clean_rel = trimmed.trim_start_matches("./").trim_start_matches(".\\");
    if base.contains('\\') && !base.contains('/') {
        format!("{base}\\{}", clean_rel.replace('/', "\\"))
    } else {
        format!("{base}/{clean_rel}")
    }
}

fn parse_array_field(value: &Value, keys: &[&str]) -> Option<Vec<Value>> {
    for key in keys {
        let Some(field) = value.get(*key) else {
            continue;
        };
        if let Some(arr) = field.as_array() {
            return Some(arr.clone());
        }
        if let Some(text) = field.as_str() {
            let trimmed = text.trim();
            if trimmed.starts_with('[') {
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed) {
                    return Some(arr);
                }
            }
        }
    }
    None
}

fn from_search_replace_blocks(path: &str, diff: &str) -> Option<TranscriptChange> {
    let mut out = Vec::new();
    let mut rest = diff;
    loop {
        let search_start = rest
            .find("<<<<<<< SEARCH")
            .or_else(|| rest.find("------- SEARCH"));
        let Some(start_idx) = search_start else {
            break;
        };
        let after_head = &rest[start_idx..];
        let Some(nl) = after_head.find('\n') else {
            break;
        };
        let body = &after_head[nl + 1..];
        let Some(sep_idx) = body.find("\n=======").or_else(|| {
            body.starts_with("=======").then_some(0)
        }) else {
            break;
        };
        let before = if sep_idx == 0 && body.starts_with("=======") {
            ""
        } else {
            body[..sep_idx].strip_suffix('\r').unwrap_or(&body[..sep_idx])
        };
        let after_sep = &body[sep_idx..];
        let after_sep_line = after_sep.trim_start_matches('\n');
        let Some(sep_nl) = after_sep_line.find('\n') else {
            break;
        };
        let replace_body = &after_sep_line[sep_nl + 1..];
        let Some(end_idx) = replace_body
            .find("\n>>>>>>> REPLACE")
            .or_else(|| replace_body.find("\n+++++++ REPLACE"))
            .or_else(|| {
                (replace_body.starts_with(">>>>>>> REPLACE")
                    || replace_body.starts_with("+++++++ REPLACE"))
                .then_some(0)
            })
        else {
            break;
        };
        let after = if end_idx == 0
            && (replace_body.starts_with(">>>>>>> REPLACE")
                || replace_body.starts_with("+++++++ REPLACE"))
        {
            ""
        } else {
            replace_body[..end_idx]
                .strip_suffix('\r')
                .unwrap_or(&replace_body[..end_idx])
        };
        out.extend(diff_lines(before, after));
        rest = &replace_body[end_idx..];
        if let Some(next_nl) = rest.trim_start_matches('\n').find('\n') {
            rest = &rest.trim_start_matches('\n')[next_nl + 1..];
        } else {
            break;
        }
    }
    (!out.is_empty()).then(|| {
        assemble([Section {
            path: path.to_owned(),
            kind: ChangeKind::Edit,
            to: None,
            lines: out,
        }])
    })
}

fn clean_unified_path(raw: &str) -> Option<String> {
    let part = raw.split('\t').next().unwrap_or(raw).trim();
    if part.is_empty() || part == "/dev/null" {
        return None;
    }
    let stripped = part
        .strip_prefix("a/")
        .or_else(|| part.strip_prefix("b/"))
        .unwrap_or(part)
        .trim();
    (!stripped.is_empty()).then(|| stripped.to_owned())
}

fn from_unified_diff(text: &str) -> Option<TranscriptChange> {
    if !text.contains("@@") {
        return None;
    }
    let mut sections: Vec<Section> = Vec::new();
    let mut pending_old: Option<String> = None;
    let mut in_hunk = false;
    for line in lines(text) {
        if let Some(old_raw) = line.strip_prefix("--- ") {
            pending_old = clean_unified_path(old_raw);
            in_hunk = false;
            continue;
        }
        if let Some(new_raw) = line.strip_prefix("+++ ") {
            let new_path = clean_unified_path(new_raw);
            let (kind, path) = match (pending_old.take(), new_path) {
                (None, Some(p)) => (ChangeKind::Add, p),
                (Some(p), None) => (ChangeKind::Delete, p),
                (Some(_), Some(p)) => (ChangeKind::Edit, p),
                (None, None) => continue,
            };
            sections.push(Section {
                path,
                kind,
                to: None,
                lines: Vec::new(),
            });
            in_hunk = false;
            continue;
        }
        if line.starts_with("diff --git ") {
            in_hunk = false;
            continue;
        }
        if line.starts_with("@@") {
            in_hunk = true;
            if let Some(current) = sections.last_mut() {
                current.lines.push(line.to_owned());
            }
            continue;
        }
        if in_hunk && line.starts_with(['+', '-', ' ']) {
            if let Some(current) = sections.last_mut() {
                current.lines.push(line.to_owned());
            }
        }
    }
    sections.retain(|s| !s.lines.is_empty() || s.kind == ChangeKind::Delete);
    (!sections.is_empty()).then(|| assemble(sections))
}

fn push_grouped_section(sections: &mut Vec<Section>, path: String, kind: ChangeKind, lines: Vec<String>) {
    if let Some(existing) = sections.iter_mut().find(|s| s.path == path && s.kind == kind) {
        existing.lines.extend(lines);
    } else {
        sections.push(Section {
            path,
            kind,
            to: None,
            lines,
        });
    }
}

fn multi_file_edits(value: &Value, items: &[Value]) -> Option<TranscriptChange> {
    let cwd = value.get("cwd").and_then(Value::as_str);
    let mut sections: Vec<Section> = Vec::new();
    for item in items {
        let Some(raw_path) = first_path(item) else {
            continue;
        };
        let path = join_cwd_path(cwd, raw_path);
        if let Some(created) = first_text_key(item, &["create", "content", "Content", "file_text"]) {
            let created_lines: Vec<_> = lines(created).map(|l| format!("+{l}")).collect();
            push_grouped_section(&mut sections, path, ChangeKind::Write, created_lines);
            continue;
        }
        if let Some(hunks) = parse_array_field(item, HUNK_LIST_KEYS) {
            let hunk_lines: Vec<_> = hunks
                .iter()
                .filter_map(|h| text_fields(h, OLD_KEYS, NEW_KEYS))
                .flat_map(|(before, after)| diff_lines(before, after))
                .collect();
            if !hunk_lines.is_empty() {
                push_grouped_section(&mut sections, path, ChangeKind::Edit, hunk_lines);
            }
            continue;
        }
        if let Some((before, after)) = text_fields(item, OLD_KEYS, NEW_KEYS) {
            push_grouped_section(&mut sections, path, ChangeKind::Edit, diff_lines(before, after));
        }
    }
    (!sections.is_empty()).then(|| assemble(sections))
}

fn normalize_tool_name(name: &str) -> String {
    let tail = name
        .rsplit_once(':')
        .map(|(_, t)| t)
        .unwrap_or(name);
    let tail = tail.rsplit_once('.').map(|(_, t)| t).unwrap_or(tail);
    tail.to_ascii_lowercase()
}

/// Derive an edit description from recorded tools. Nothing is executed or written.
pub fn change(name: &str, input: &Value) -> Option<TranscriptChange> {
    let parsed = input
        .as_str()
        .and_then(|source| serde_json::from_str::<Value>(source).ok());
    let value = parsed
        .as_ref()
        .filter(|parsed| !parsed.is_null())
        .unwrap_or(input);
    if let Some(text) = value.as_str() {
        return from_patch(text).or_else(|| from_unified_diff(text));
    }
    if !value.is_object() {
        return None;
    }
    let tool = normalize_tool_name(name);
    let command_array = value["command"].as_array().map(|parts| {
        parts
            .iter()
            .map(|part| part.as_str().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n")
    });
    let command = command_array.as_deref().or_else(|| {
        value
            .get("command")
            .filter(|value| !value.is_null())
            .unwrap_or(&value["cmd"])
            .as_str()
    });
    for candidate in [
        value["input"].as_str(),
        value["patch"].as_str(),
        value["patchText"].as_str(),
        value["patch_text"].as_str(),
        value["diff"].as_str(),
        command,
    ]
    .into_iter()
    .flatten()
    {
        if candidate.contains(PATCH) {
            return from_patch(candidate);
        }
    }
    if matches!(
        tool.as_str(),
        "apply_patch" | "patch" | "patch_file" | "apply_diff" | "replace_in_file" | "edit_file"
    ) {
        for candidate in [
            value["patch"].as_str(),
            value["patchText"].as_str(),
            value["patch_text"].as_str(),
            value["diff"].as_str(),
            value["input"].as_str(),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(unified) = from_unified_diff(candidate) {
                return Some(unified);
            }
        }
    }

    // Multi-file batch edit tools (e.g. mcp_agy-fast_fast_apply_edits, multi_replace_string_in_file)
    if tool == "apply_edits"
        || tool == "fast_apply_edits"
        || tool.ends_with("_apply_edits")
        || tool == "multi_replace_string_in_file"
        || tool == "multiedit"
        || tool == "multi_edit"
    {
        if let Some(items) = parse_array_field(value, &["edits", "replacements", "files"]) {
            if items.iter().any(|item| first_path(item).is_some()) {
                return multi_file_edits(value, &items);
            }
        }
    }

    let raw_path = first_path(value)?;
    let path = join_cwd_path(value.get("cwd").and_then(Value::as_str), raw_path);

    // Cline / Kilo SEARCH-REPLACE blocks inside `diff`
    if matches!(tool.as_str(), "replace_in_file" | "apply_diff" | "edit_file" | "edit") {
        if let Some(diff_text) = value.get("diff").and_then(Value::as_str) {
            if let Some(sr) = from_search_replace_blocks(&path, diff_text) {
                return Some(sr);
            }
        }
    }

    let (kind, lines) = match tool.as_str() {
        "edit"
        | "edit_file"
        | "file_edit"
        | "replace"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "replace_in_file"
        | "replace_string_in_file"
        | "multiedit"
        | "multi_edit"
        | "str_replace"
        | "strreplace"
        | "search_replace"
        | "patch_file"
        | "update_file"
        | "modify_file"
        | "insert_edit_into_file" => {
            if let Some(hunks) = parse_array_field(value, HUNK_LIST_KEYS) {
                let hunk_lines: Vec<_> = hunks
                    .iter()
                    .filter_map(|edit| text_fields(edit, OLD_KEYS, NEW_KEYS))
                    .flat_map(|(before, after)| diff_lines(before, after))
                    .collect();
                if hunk_lines.is_empty() {
                    return None;
                }
                (ChangeKind::Edit, hunk_lines)
            } else if let Some((before, after)) = text_fields(value, OLD_KEYS, NEW_KEYS) {
                (ChangeKind::Edit, diff_lines(before, after))
            } else if let Some(code_edit) = first_text_key(value, &["code_edit", "code"]) {
                (
                    ChangeKind::Edit,
                    lines(code_edit).map(|line| format!("+{line}")).collect(),
                )
            } else {
                return None;
            }
        }
        "write"
        | "write_file"
        | "write_to_file"
        | "create_file"
        | "save_file"
        | "overwrite_file"
        | "new_file"
        | "notebook_edit"
        | "edit_notebook_file"
        | "edit_notebook" => {
            let body = first_text_key(value, WRITE_KEYS)?;
            let is_append = value.get("Append").and_then(Value::as_bool).unwrap_or(false)
                || value.get("append").and_then(Value::as_bool).unwrap_or(false);
            (
                if is_append { ChangeKind::Edit } else { ChangeKind::Write },
                lines(body).map(|line| format!("+{line}")).collect(),
            )
        }
        "str_replace_editor" => match value["command"].as_str().unwrap_or("") {
            "str_replace" => (
                ChangeKind::Edit,
                diff_lines(value["old_str"].as_str()?, value["new_str"].as_str()?),
            ),
            "create" => (
                ChangeKind::Write,
                lines(first_text_key(value, &["file_text", "content"])?)
                    .map(|line| format!("+{line}"))
                    .collect(),
            ),
            "insert" => (
                ChangeKind::Edit,
                lines(value["new_str"].as_str()?)
                    .map(|line| format!("+{line}"))
                    .collect(),
            ),
            _ => return None,
        },
        "delete" | "delete_file" | "remove_file" => (ChangeKind::Delete, Vec::new()),
        _ => return None,
    };
    Some(assemble([Section {
        path,
        kind,
        to: None,
        lines,
    }]))
}

fn decode_uri(value: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut remaining = value.as_bytes();
    while let Some((&start, tail)) = remaining.split_first() {
        if start != b'%' {
            bytes.push(start);
            remaining = tail;
            continue;
        }
        let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let code = u8::from_str_radix(hex, 16).ok()?;
        if b";/?:@&=+$,#".contains(&code) {
            bytes.extend_from_slice(&remaining[..3]);
        } else {
            bytes.push(code);
        }
        remaining = &tail[2..];
    }
    String::from_utf8(bytes).ok()
}

pub fn from_antigravity(
    content: &str,
    written: &HashMap<String, String>,
) -> Option<TranscriptChange> {
    static NAMED: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"\btool to: (.+?)(?:\.\s|\.?\n|$)").ok());
    if let Some((head, body)) = content.split_once("[diff_block_start]") {
        let path = NAMED
            .as_ref()?
            .captures(head)?
            .get(1)?
            .as_str()
            .trim()
            .to_owned();
        let body = body
            .split_once("[diff_block_end]")
            .map_or(body, |(body, _)| body);
        let selected: Vec<_> = lines(body)
            .filter(|line| diff_line(line))
            .map(str::to_owned)
            .collect();
        return (!selected.is_empty()).then(|| {
            assemble([Section {
                path,
                kind: ChangeKind::Edit,
                to: None,
                lines: selected,
            }])
        });
    }
    let path = antigravity_created_path(content)?;
    let text = written.get(&path.to_lowercase())?;
    Some(assemble([Section {
        path,
        kind: ChangeKind::Write,
        to: None,
        lines: lines(text).map(|line| format!("+{line}")).collect(),
    }]))
}

pub(super) fn antigravity_created_path(content: &str) -> Option<String> {
    static CREATED: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"Created file file:///?(\S+) with requested content").ok());
    let path = CREATED.as_ref()?.captures(content)?.get(1)?.as_str();
    let mut path = decode_uri(path).unwrap_or_else(|| path.to_owned());
    if !matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()) {
        path.insert(0, '/');
    }
    Some(path)
}
